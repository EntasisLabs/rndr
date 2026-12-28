//! The small person with a face that can take shapes. `smile` widens the left side
//! of the head and `blink` makes it taller, and `rest` changes nothing. Its hat
//! smiles too, and has a shape without a name.
#![allow(dead_code, reason = "not every test needs each file")]

use serde_json::{json, Value};

use super::super::glam::Vec3;

/// How far a shape takes a vertex of the head.
pub const SMILE: Vec3 = Vec3::new(0.3, 0.0, 0.0);
/// The same for the top of it.
pub const BLINK: Vec3 = Vec3::new(0.0, 0.1, 0.0);
/// The vertices of the head in the first mesh.
pub const HEAD: std::ops::Range<usize> = 104..156;

fn smiles(vertex: usize) -> bool {
    HEAD.contains(&vertex) && super::body(super::arms_out).places[vertex].x > 0.0
}

fn blinks(vertex: usize) -> bool {
    (HEAD.end - 4..HEAD.end).contains(&vertex)
}

/// A `.glb` in its two parts.
pub struct File {
    pub json: Value,
    pub bin: Vec<u8>,
}

impl File {
    pub fn read(file: &[u8]) -> Self {
        let long = u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
        let json = serde_json::from_slice(&file[20..20 + long]).unwrap();
        let bin = file[28 + long..].to_vec();
        Self { json, bin }
    }

    pub fn write(mut self) -> Vec<u8> {
        self.json["buffers"][0]["byteLength"] = json!(self.bin.len());
        let mut text = serde_json::to_vec(&self.json).unwrap();
        text.resize(text.len().next_multiple_of(4), b' ');
        let mut file = b"glTF".to_vec();
        let whole = 28 + text.len() + self.bin.len();
        for number in [2, whole, text.len()] {
            file.extend((number as u32).to_le_bytes());
        }
        file.extend(b"JSON");
        file.extend(&text);
        file.extend((self.bin.len() as u32).to_le_bytes());
        file.extend(b"BIN\0");
        file.extend(&self.bin);
        file
    }

    fn add(&mut self, list: &str, value: Value) -> usize {
        let list = self.json[list].as_array_mut().unwrap();
        list.push(value);
        list.len() - 1
    }

    fn view(&mut self, bytes: impl IntoIterator<Item = u8>) -> usize {
        let start = self.bin.len();
        self.bin.extend(bytes);
        let long = self.bin.len() - start;
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        let view = json!({"buffer": 0, "byteOffset": start, "byteLength": long});
        self.add("bufferViews", view)
    }

    /// Numbers that belong together in threes, or one by one.
    pub fn floats<const N: usize>(&mut self, all: &[[f32; N]]) -> usize {
        let bytes = all.as_flattened().iter().flat_map(|v| v.to_le_bytes());
        let view = self.view(bytes);
        let bound = |pick: fn(f32, f32) -> f32| {
            let all = all.iter().copied();
            let all = all.reduce(|a, b| std::array::from_fn(|i| pick(a[i], b[i])));
            json!(all.unwrap().to_vec())
        };
        let kind = ["SCALAR", "VEC2", "VEC3", "VEC4"][N - 1];
        let value = json!({"bufferView": view, "componentType": 5126, "count": all.len(),
            "type": kind, "min": bound(f32::min), "max": bound(f32::max)});
        self.add("accessors", value)
    }

    /// Adds an animation of the weights of the first mesh, and maybe of the hips.
    pub fn animate(&mut self, name: &str, times: &[f32], weights: &[[f32; 3]], step: Option<Vec3>) {
        let times: Vec<[f32; 1]> = times.iter().map(|time| [*time]).collect();
        let weights: Vec<[f32; 1]> = weights.iter().flatten().map(|w| [*w]).collect();
        let (input, weights) = (self.floats(&times), self.floats(&weights));
        // The hips count in centimetres, from what turns them.
        let rest = self.json["nodes"][0]["matrix"].as_array().unwrap();
        let rest = [12, 13, 14].map(|at| rest[at].as_f64().unwrap() as f32);
        let mut places = vec![rest; times.len()];
        *places.last_mut().unwrap() = (Vec3::from(rest) + step.unwrap_or_default()).to_array();
        let places = self.floats(&places);
        let person = self.person();
        let value = json!({"name": name,
            "samplers": [{"input": input, "output": weights}, {"input": input, "output": places}],
            "channels": [
                {"sampler": 0, "target": {"node": person, "path": "weights"}},
                {"sampler": 1, "target": {"node": 0, "path": "translation"}}]});
        self.add("animations", value);
    }

    fn person(&self) -> usize {
        let nodes = self.json["nodes"].as_array().unwrap();
        nodes.iter().position(|node| node["mesh"] == 0).unwrap()
    }
}

/// The file, before it is written. Its animation `Talk` only moves the face: it
/// smiles after half a second, and stops. `Greet` also takes a step.
pub fn parts() -> File {
    let mut file = File::read(&super::glb());
    let count = super::body(super::arms_out).places.len();
    let smile: Vec<[f32; 3]> = (0..count)
        .map(|at| if smiles(at) { SMILE } else { Vec3::ZERO }.to_array())
        .collect();
    let smile = file.floats(&smile);
    let top: Vec<usize> = (0..count).filter(|at| blinks(*at)).collect();
    let places = file.view(top.iter().flat_map(|at| (*at as u16).to_le_bytes()));
    let values = top.iter().flat_map(|_| BLINK.to_array());
    let values = file.view(values.flat_map(f32::to_le_bytes));
    let sparse = json!({"count": top.len(),
        "indices": {"bufferView": places, "componentType": 5123},
        "values": {"bufferView": values}});
    let vec3 = json!({"componentType": 5126, "count": count, "type": "VEC3"});
    let mut blink = vec3.clone();
    blink["sparse"] = sparse;
    let blink = file.add("accessors", blink);
    // Blender leaves out what is all zeros.
    let rest = file.add("accessors", vec3);
    let mesh = &mut file.json["meshes"][0];
    mesh["primitives"][0]["targets"] =
        json!([{"POSITION": smile}, {"POSITION": blink}, {"POSITION": rest}]);
    mesh["weights"] = json!([0.0, 0.25, 0.0]);
    mesh["extras"] = json!({"targetNames": ["blendShape1.smile", "blendShape1.blink", "blendShape1.rest"], "other": [1]});

    // A flat hat, which says which way it faces.
    let hat = [
        [-0.1, 1.8, -0.1],
        [-0.1, 1.8, 0.1],
        [0.1, 1.8, 0.1],
        [0.1, 1.8, -0.1],
    ];
    let places = file.floats(&hat);
    let normals = file.floats(&[[0.0, 1.0, 0.0]; 4]);
    let joints = file.view([2u8, 0, 0, 0].repeat(4));
    let joints = json!({"bufferView": joints, "componentType": 5121, "count": 4, "type": "VEC4"});
    let joints = file.add("accessors", joints);
    let shares = file.floats(&[[1.0, 0.0, 0.0, 0.0]; 4]);
    let corners = file.view([0u16, 1, 2, 0, 2, 3].into_iter().flat_map(u16::to_le_bytes));
    let corners =
        json!({"bufferView": corners, "componentType": 5123, "count": 6, "type": "SCALAR"});
    let corners = file.add("accessors", corners);
    let up = file.floats(&[[0.0, 0.2, 0.0]; 4]);
    let turn = file.floats(&[[1.0, -1.0, 0.0]; 4]);
    let hat = json!({"name": "Hat", "primitives": [{
        "attributes": {"POSITION": places, "NORMAL": normals, "JOINTS_0": joints,
            "WEIGHTS_0": shares},
        "indices": corners, "targets": [{"POSITION": up}, {"POSITION": up, "NORMAL": turn}]}],
        "extras": {"targetNames": [7, "blendShape1.smile"]}});
    let hat = file.add("meshes", hat);
    let node = file.add("nodes", json!({"mesh": hat, "skin": 0}));
    let nodes = &mut file.json["scenes"][0]["nodes"];
    nodes.as_array_mut().unwrap().push(json!(node));

    let talk = [[0.0, 0.25, 0.0], [1.0, 0.25, 0.0], [0.0, 0.25, 0.0]];
    file.animate("Talk", &[0.0, 0.5, 1.0], &talk, None);
    let step = Some(Vec3::Y * 100.0);
    file.animate("Greet", &[0.0, 1.0], &[[0.5, 0.25, 0.0]; 2], step);
    file
}

/// The person as a `.glb`.
pub fn glb() -> Vec<u8> {
    parts().write()
}

/// Only the skeleton of someone else and `Talk`, whose shapes are written another way.
pub fn talk() -> Vec<u8> {
    let mut file = parts();
    for node in file.json["nodes"].as_array_mut().unwrap() {
        if let Some(name) = node["name"].as_str() {
            node["name"] = json!(name.replace("rig:", "other").replace("Left", "Port"));
        }
    }
    let all = file.json["animations"].as_array_mut().unwrap();
    all.retain(|animation| animation["name"] == "Talk");
    file.json["meshes"][0]["extras"]["targetNames"][0] = json!("SMILE_");
    file.write()
}

/// The person as an FBX file, where `Wave` also makes it smile until it ends. The
/// smile goes by way of another shape.
pub fn fbx() -> Vec<u8> {
    let file = String::from_utf8(super::fbx(true)).unwrap();
    let count = super::body(super::arms_out).places.len();
    let shape = |id: usize, name: &str, of: fn(usize) -> bool, by: Vec3| {
        let all: Vec<usize> = (0..count).filter(|at| of(*at)).collect();
        // It counts in centimetres, and has +Z up.
        let by = Vec3::new(by.x, -by.z, by.y) * 100.0;
        let (long, indexes) = (all.len(), format!("{all:?}"));
        let offsets = format!("{:?}", by.to_array().repeat(long));
        let list = |all: &str| all.trim_matches(['[', ']']).to_owned();
        format!(
            r#"Geometry: {id}, "Geometry::{name}", "Shape" {{ Version: 100
            Indexes: *{long} {{ a: {} }}
            Vertices: *{} {{ a: {} }}
            Normals: *{} {{ a: {} }} }}
            "#,
            list(&indexes),
            long * 3,
            list(&offsets),
            long * 3,
            list(&format!("{:?}", vec![0.0; long * 3])),
        )
    };
    let channel = |id: usize, name: &str, percent: f32, steps: &str, count: usize| {
        format!(
            r#"Deformer: {id}, "SubDeformer::{name}", "BlendShapeChannel" {{ Version: 100
            DeformPercent: {percent:?}
            FullWeights: *{count} {{ a: {steps} }} 
            Properties70: {{ P: "DeformPercent", "Number", "", "A",{percent:?} }} }}
            "#
        )
    };
    let mut objects = shape(30, "half", smiles, Vec3::Y);
    objects += &shape(31, "whole", smiles, SMILE);
    objects += &shape(32, "blink", blinks, BLINK);
    objects += "Deformer: 33, \"Deformer::\", \"BlendShape\" { Version: 101 }\n";
    objects += &channel(34, "smile", 0.0, "50,100", 2);
    objects += &channel(35, "blink", 25.0, "100", 1);
    objects += r#"AnimationCurveNode: 36, "AnimCurveNode::DeformPercent", "" { }
        AnimationCurve: 37, "AnimCurve::", "" { KeyVer: 4009
        KeyTime: *2 { a: 0,46186158000 }
        KeyValueFloat: *2 { a: 0,100 }
        KeyAttrFlags: *1 { a: 4 }
        KeyAttrDataFloat: *4 { a: 0,0,0,0 }
        KeyAttrRefCount: *1 { a: 2 } }
        "#;
    let links = r#"C: "OO",33,10
        C: "OO",34,33
        C: "OO",35,33
        C: "OO",30,34
        C: "OO",31,34
        C: "OO",32,35
        C: "OO",36,2
        C: "OP",36,34,"DeformPercent"
        C: "OP",37,36,"d|DeformPercent"
        "#;
    let file = file.replace("Objects: {\n", &format!("Objects: {{\n{objects}"));
    let file = file.replace("Connections: {\n", &format!("Connections: {{\n{links}"));
    file.into_bytes()
}
