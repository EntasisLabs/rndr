//! Models whose numbers are stored small, as files for the web often are.
//!
//! `KHR_mesh_quantization` has places, normals and spots on pictures as whole numbers.
//! They are made ordinary ones here, so that nothing else has to know.

use std::borrow::Cow;
use std::collections::BTreeSet;

use base64::prelude::{Engine, BASE64_STANDARD};
use serde_json::{json, Value};

use crate::sides::File;

const NAME: &str = "KHR_mesh_quantization";
const FLOAT: u64 = 5126;

/// The file with ordinary numbers in it, which most are already.
pub(crate) fn to_plain(file: &[u8]) -> Result<Cow<'_, [u8]>, String> {
    let Some(mut parts) = File::split(file) else {
        return Ok(Cow::Borrowed(file));
    };
    let mut needs = list(&parts.json, "extensionsRequired").iter();
    let mut needs_a = |what: &str| needs.any(|n| n.as_str().is_some_and(|n| n.contains(what)));
    if needs_a("compression") {
        return Err(
            "it is compressed for the web. Get the original file, or export it \
                    without compression"
                .into(),
        );
    }
    if !list(&parts.json, "extensionsUsed")
        .iter()
        .any(|name| name == NAME)
    {
        return Ok(Cow::Borrowed(file));
    }
    let cut = || "it is cut short".to_owned();
    let small = small(&parts.json);
    let mut all = Vec::new();
    let mut views = Vec::new();
    let first = list(&parts.json, "bufferViews").len();
    let place = list(&parts.json, "buffers").len();
    for at in &small {
        let floats = read(&parts, *at).ok_or_else(cut)?;
        let from = all.len();
        all.extend(floats.numbers.iter().flat_map(|n| n.to_le_bytes()));
        let view = json!({"buffer": place, "byteOffset": from, "byteLength": all.len() - from});
        let accessor = parts.json["accessors"].get_mut(*at);
        let accessor = accessor.and_then(Value::as_object_mut).ok_or_else(cut)?;
        accessor.remove("normalized");
        accessor.insert("bufferView".into(), json!(first + views.len()));
        accessor.insert("byteOffset".into(), json!(0));
        accessor.insert("componentType".into(), json!(FLOAT));
        let [low, high] = floats.bounds();
        accessor.insert("min".into(), json!(low));
        accessor.insert("max".into(), json!(high));
        views.push(view);
    }
    if !views.is_empty() {
        let uri = BASE64_STANDARD.encode(&all);
        let uri = format!("data:application/octet-stream;base64,{uri}");
        push(
            &mut parts.json,
            "buffers",
            vec![json!({"byteLength": all.len(), "uri": uri})],
        );
        push(&mut parts.json, "bufferViews", views);
    }
    for list in ["extensionsRequired", "extensionsUsed"] {
        if let Some(names) = parts.json.get_mut(list).and_then(Value::as_array_mut) {
            names.retain(|name| name != NAME);
        }
        // An empty list isn't allowed.
        if parts.json[list].as_array().is_some_and(Vec::is_empty) {
            parts.json.as_object_mut().map(|json| json.remove(list));
        }
    }
    Ok(Cow::Owned(parts.join()))
}

fn list<'a>(json: &'a Value, name: &str) -> &'a [Value] {
    json[name].as_array().map_or(&[], Vec::as_slice)
}

fn push(json: &mut Value, name: &str, new: Vec<Value>) {
    if let Some(all) = json[name].as_array_mut() {
        all.extend(new);
    }
}

fn number(json: &Value, name: &str) -> Option<usize> {
    usize::try_from(json.get(name)?.as_u64()?).ok()
}

/// The accessors that only such a file has as whole numbers.
fn small(json: &Value) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let pieces = list(json, "meshes").iter();
    for piece in pieces.flat_map(|mesh| list(mesh, "primitives")) {
        let shapes = list(piece, "targets").iter();
        for uses in std::iter::once(&piece["attributes"]).chain(shapes) {
            for (name, at) in uses.as_object().into_iter().flatten() {
                let kinds = ["POSITION", "NORMAL", "TANGENT", "TEXCOORD"];
                let at = at.as_u64().and_then(|at| usize::try_from(at).ok());
                if let Some(at) = at.filter(|_| kinds.iter().any(|kind| name.starts_with(kind))) {
                    let kind = list(json, "accessors").get(at);
                    if kind.is_some_and(|a| a["componentType"].as_u64() != Some(FLOAT)) {
                        found.insert(at);
                    }
                }
            }
        }
    }
    found
}

struct Floats {
    numbers: Vec<f32>,
    /// How many belong together.
    each: usize,
}

impl Floats {
    fn bounds(&self) -> [Vec<f32>; 2] {
        let of = |at: usize| self.numbers.iter().skip(at).step_by(self.each).copied();
        let low = (0..self.each).map(|at| of(at).fold(f32::INFINITY, f32::min));
        let high = (0..self.each).map(|at| of(at).fold(f32::NEG_INFINITY, f32::max));
        [low.collect(), high.collect()]
    }
}

/// The numbers of an accessor. `None` when the file hasn't got all of them.
fn read(file: &File<'_>, at: usize) -> Option<Floats> {
    let accessor = list(&file.json, "accessors").get(at)?;
    let count = number(accessor, "count")?;
    let each = match accessor["type"].as_str()? {
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        _ => return None,
    };
    let kind = accessor["componentType"].as_u64()?;
    let size = match kind {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        _ => return None,
    };
    let normal = accessor["normalized"].as_bool() == Some(true);
    let mut numbers = vec![0.0; count.checked_mul(each).filter(|all| *all < 1 << 28)?];
    if let Some(view) = number(accessor, "bufferView") {
        let from = number(accessor, "byteOffset").unwrap_or(0);
        let step = number(list(&file.json, "bufferViews").get(view)?, "byteStride");
        let step = step.unwrap_or(each * size);
        let bytes = view_of(file, view)?;
        for (n, number) in numbers.iter_mut().enumerate() {
            let at = from + n / each * step + n % each * size;
            *number = whole(bytes.get(at..at + size)?, kind, normal)?;
        }
    }
    let sparse = &accessor["sparse"];
    if let Some(changed) = number(sparse, "count") {
        let [places, values] = [&sparse["indices"], &sparse["values"]];
        let wide = match places["componentType"].as_u64()? {
            5121 => 1,
            5123 => 2,
            5125 => 4,
            _ => return None,
        };
        let from = |part: &Value| number(part, "byteOffset").unwrap_or(0);
        let which = view_of(file, number(places, "bufferView")?)?;
        let which = which.get(from(places)..)?;
        let new = view_of(file, number(values, "bufferView")?)?;
        let new = new.get(from(values)..)?;
        for n in 0..changed {
            let bytes = which.get(n * wide..(n + 1) * wide)?;
            let place = bytes
                .iter()
                .rev()
                .fold(0, |all, b| all << 8 | usize::from(*b));
            for part in 0..each {
                let at = (n * each + part) * size;
                let value = whole(new.get(at..at + size)?, kind, normal)?;
                *numbers.get_mut(place.checked_mul(each)? + part)? = value;
            }
        }
    }
    Some(Floats { numbers, each })
}

fn whole(bytes: &[u8], kind: u64, normal: bool) -> Option<f32> {
    let (number, most) = match (kind, bytes) {
        (5120, [a]) => (f32::from(i8::from_le_bytes([*a])), 127.0),
        (5121, [a]) => (f32::from(*a), 255.0),
        (5122, [a, b]) => (f32::from(i16::from_le_bytes([*a, *b])), 32767.0),
        (5123, [a, b]) => (f32::from(u16::from_le_bytes([*a, *b])), 65535.0),
        _ => return None,
    };
    Some(if normal {
        (number / most).max(-1.0)
    } else {
        number
    })
}

fn view_of<'a>(file: &'a File<'_>, at: usize) -> Option<Cow<'a, [u8]>> {
    let view = list(&file.json, "bufferViews").get(at)?;
    let buffer = number(view, "buffer")?;
    let from = number(view, "byteOffset").unwrap_or(0);
    let range = from..from.checked_add(number(view, "byteLength")?)?;
    let uri = list(&file.json, "buffers").get(buffer)?.get("uri");
    match uri.and_then(Value::as_str) {
        Some(uri) => {
            let all = crate::model::inline(uri)?;
            Some(Cow::Owned(all.get(range)?.to_vec()))
        }
        // Past the size and the kind of the chunk.
        None => Some(Cow::Borrowed(file.rest?.get(8..)?.get(range)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Model;

    /// A box of 2 by 1 by 1 metres whose places are bytes, in a node that makes them
    /// that large.
    fn small_box() -> Vec<u8> {
        let mut bytes = Vec::new();
        for n in 0..8_u8 {
            let side = |bit: u8| if n >> bit & 1 == 1 { 127_u8 } else { 129 };
            // Each starts at a whole four.
            bytes.extend([side(0), side(1), side(2), 0]);
        }
        let corners = bytes.len();
        bytes.extend([
            0_u8, 1, 3, 0, 3, 2, 4, 6, 7, 4, 7, 5, 0, 4, 5, 0, 5, 1, 2, 3, 7, 2, 7, 6, 0, 2, 6, 0,
            6, 4, 1, 5, 7, 1, 7, 3,
        ]);
        let uri = BASE64_STANDARD.encode(&bytes);
        json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": [NAME],
            "extensionsRequired": [NAME],
            "buffers": [{"byteLength": bytes.len(),
                "uri": format!("data:application/octet-stream;base64,{uri}")}],
            "bufferViews": [
                {"buffer": 0, "byteLength": corners, "byteStride": 4},
                {"buffer": 0, "byteOffset": corners, "byteLength": 36},
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5120, "normalized": true, "count": 8,
                    "type": "VEC3", "min": [-127, -127, -127], "max": [127, 127, 127]},
                {"bufferView": 1, "componentType": 5121, "count": 36, "type": "SCALAR"},
            ],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
            "nodes": [{"mesh": 0, "scale": [1.0, 0.5, 0.5]}],
            "scenes": [{"nodes": [0]}],
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn whole_numbers_are_read_like_others() {
        let model = Model::read(small_box()).unwrap();
        let size = model.size();
        assert!(
            size.distance(glam::Vec3::new(2.0, 1.0, 1.0)) < 1e-3,
            "{size}"
        );
        // What it keeps has nothing special in it.
        let kept = to_plain(model.file()).unwrap();
        assert!(matches!(kept, Cow::Borrowed(_)));
    }

    #[test]
    fn a_parent_that_isnt_in_the_scene_doesnt_matter() {
        let text = String::from_utf8(small_box()).unwrap();
        let node = r#""nodes":[{"mesh":0,"scale":[1.0,0.5,0.5]}]"#;
        assert!(text.contains(node));
        let other = r#""nodes":[{"mesh":0,"scale":[1.0,0.5,0.5]},{"children":[0]},"#;
        let more = text.replace(node, &format!(r#"{other}{{"children":[0]}}]"#));
        // The scene has the first of the two.
        let more = more.replace(r#""scenes":[{"nodes":[0]}]"#, r#""scenes":[{"nodes":[1]}]"#);
        let model = Model::read(more.clone().into_bytes()).unwrap();
        assert!((model.size().x - 2.0).abs() < 1e-3);
        let both = more.replace(
            r#""scenes":[{"nodes":[1]}]"#,
            r#""scenes":[{"nodes":[1,2]}]"#,
        );
        let error = Model::read(both.into_bytes()).unwrap_err();
        assert!(error.contains("two parents"), "{error}");
    }

    #[test]
    fn a_place_far_outside_the_file_is_an_error() {
        let text = String::from_utf8(small_box()).unwrap();
        let far = format!(r#""bufferView":0,"byteOffset":{},"#, u64::MAX);
        let more = text.replacen(r#""bufferView":0,"#, &far, 1);
        assert_ne!(more, text);
        assert!(Model::read(more.clone().into_bytes()).is_err());
        assert!(crate::Motions::read(more.into_bytes()).is_err());
    }

    #[test]
    fn one_that_is_compressed_says_so() {
        let text = String::from_utf8(small_box()).unwrap();
        let more = text.replace(NAME, "EXT_meshopt_compression");
        let error = Model::read(more.into_bytes()).unwrap_err();
        assert!(error.contains("without compression"), "{error}");
    }

    #[test]
    fn one_that_is_cut_short_says_so() {
        let text = String::from_utf8(small_box()).unwrap();
        let more = text.replace("\"count\":8", "\"count\":9");
        assert!(more != text);
        let error = Model::read(more.into_bytes()).unwrap_err();
        assert!(error.contains("cut short"), "{error}");
    }
}
