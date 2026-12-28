//! Export any [`Form`] as a self-contained binary glTF 2.0 (`.glb`) file.

use std::collections::HashMap;

use glam::{Vec2, Vec3};
use rndr_core::Color;
use serde_json::{json, Map, Value};

use crate::document::Look;
use crate::form::Form;

/// glTF 2.0 binary container constants.
const GLB_MAGIC: u32 = 0x4654_6C67; // "glTF"
const GLB_VERSION: u32 = 2;
const CHUNK_JSON: u32 = 0x4E4F_534A; // "JSON"
const CHUNK_BIN: u32 = 0x004E_4942; // "BIN\0"

/// glTF 2.0 WebGL / accessor enum constants.
const TARGET_ARRAY_BUFFER: u32 = 34962;
const TARGET_ELEMENT_ARRAY_BUFFER: u32 = 34963;
const COMPONENT_UNSIGNED_INT: u32 = 5125;
const COMPONENT_FLOAT: u32 = 5126;
const MODE_TRIANGLES: u32 = 4;

fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn canon_f32(v: f32) -> f32 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

fn vertex_key(pos: Vec3, normal: Vec3, uv: Vec2) -> [u32; 8] {
    [
        canon_f32(pos.x).to_bits(),
        canon_f32(pos.y).to_bits(),
        canon_f32(pos.z).to_bits(),
        canon_f32(normal.x).to_bits(),
        canon_f32(normal.y).to_bits(),
        canon_f32(normal.z).to_bits(),
        canon_f32(uv.x).to_bits(),
        canon_f32(uv.y).to_bits(),
    ]
}

/// Serialize `form` into a valid binary glTF 2.0 (`.glb`) byte buffer.
pub(crate) fn to_glb(form: &Form, name: &str, color: Color, look: Look) -> Vec<u8> {
    let raw_vertices = &form.mesh().vertices;
    if raw_vertices.len() < 3 {
        return Vec::new();
    }

    let size = form.size();
    let inv_size = Vec3::new(
        if size.x.abs() > 1e-9 {
            1.0 / size.x
        } else {
            1.0
        },
        if size.y.abs() > 1e-9 {
            1.0 / size.y
        } else {
            1.0
        },
        if size.z.abs() > 1e-9 {
            1.0 / size.z
        } else {
            1.0
        },
    );

    // Un-normalize vertices back to scene dimensions (meters) and deduplicate into indexed triangles.
    let tri_vert_count = raw_vertices.len() - (raw_vertices.len() % 3);
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(tri_vert_count);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(tri_vert_count);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(tri_vert_count);
    let mut indices: Vec<u32> = Vec::with_capacity(tri_vert_count);
    let mut dedup: HashMap<[u32; 8], u32> = HashMap::with_capacity(tri_vert_count);

    let mut min_pos = Vec3::splat(f32::INFINITY);
    let mut max_pos = Vec3::splat(f32::NEG_INFINITY);

    for v in &raw_vertices[..tri_vert_count] {
        let pos = v.at * size;
        let normal = (v.normal * inv_size).normalize_or(Vec3::Y);
        let uv = v.uv;
        let key = vertex_key(pos, normal, uv);
        let idx = *dedup.entry(key).or_insert_with(|| {
            let next = positions.len() as u32;
            let pos_clean = Vec3::new(canon_f32(pos.x), canon_f32(pos.y), canon_f32(pos.z));
            let nrm_clean = Vec3::new(
                canon_f32(normal.x),
                canon_f32(normal.y),
                canon_f32(normal.z),
            );
            let uv_clean = Vec2::new(canon_f32(uv.x), canon_f32(uv.y));
            min_pos = min_pos.min(pos_clean);
            max_pos = max_pos.max(pos_clean);
            positions.push(pos_clean.to_array());
            normals.push(nrm_clean.to_array());
            uvs.push(uv_clean.to_array());
            next
        });
        indices.push(idx);
    }

    let vert_count = positions.len();
    let index_count = indices.len();
    if vert_count == 0 || index_count < 3 {
        return Vec::new();
    }

    // Pack binary buffer: POSITION | NORMAL | TEXCOORD_0 | INDICES (all 4-byte aligned).
    let pos_bytes = vert_count * 3 * 4;
    let normal_bytes = vert_count * 3 * 4;
    let uv_bytes = vert_count * 2 * 4;
    let idx_bytes = index_count * 4;

    let pos_offset = 0usize;
    let normal_offset = pos_offset + pos_bytes;
    let uv_offset = normal_offset + normal_bytes;
    let idx_offset = uv_offset + uv_bytes;
    let bin_len = idx_offset + idx_bytes;

    let mut bin = Vec::with_capacity((bin_len + 3) & !3);
    for p in &positions {
        for c in p {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    for n in &normals {
        for c in n {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    for t in &uvs {
        for c in t {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    for &i in &indices {
        bin.extend_from_slice(&i.to_le_bytes());
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }

    // Build glTF 2.0 PBR metallic-roughness material.
    let base_r = srgb_to_linear(color.r);
    let base_g = srgb_to_linear(color.g);
    let base_b = srgb_to_linear(color.b);
    let alpha = (color.a * look.opacity).clamp(0.0, 1.0);
    let metallic = look.metallic.clamp(0.0, 1.0);
    let roughness = look.effective_roughness();

    let mut material = Map::new();
    material.insert("name".into(), json!(name));
    material.insert(
        "pbrMetallicRoughness".into(),
        json!({
            "baseColorFactor": [base_r, base_g, base_b, alpha],
            "metallicFactor": metallic,
            "roughnessFactor": roughness,
        }),
    );
    if look.glow > 0.0 {
        let glow = look.glow.clamp(0.0, 1.0);
        material.insert(
            "emissiveFactor".into(),
            json!([
                (base_r * glow).clamp(0.0, 1.0),
                (base_g * glow).clamp(0.0, 1.0),
                (base_b * glow).clamp(0.0, 1.0),
            ]),
        );
    }
    if look.opacity < 0.995 {
        material.insert("alphaMode".into(), json!("BLEND"));
    }

    let doc = json!({
        "asset": {
            "version": "2.0",
            "generator": "rndr_motion",
        },
        "scene": 0,
        "scenes": [{
            "name": name,
            "nodes": [0],
        }],
        "nodes": [{
            "name": name,
            "mesh": 0,
        }],
        "meshes": [{
            "name": name,
            "primitives": [{
                "attributes": {
                    "POSITION": 0,
                    "NORMAL": 1,
                    "TEXCOORD_0": 2,
                },
                "indices": 3,
                "material": 0,
                "mode": MODE_TRIANGLES,
            }],
        }],
        "materials": [Value::Object(material)],
        "accessors": [
            {
                "bufferView": 0,
                "byteOffset": 0,
                "componentType": COMPONENT_FLOAT,
                "count": vert_count,
                "type": "VEC3",
                "min": [min_pos.x, min_pos.y, min_pos.z],
                "max": [max_pos.x, max_pos.y, max_pos.z],
            },
            {
                "bufferView": 1,
                "byteOffset": 0,
                "componentType": COMPONENT_FLOAT,
                "count": vert_count,
                "type": "VEC3",
            },
            {
                "bufferView": 2,
                "byteOffset": 0,
                "componentType": COMPONENT_FLOAT,
                "count": vert_count,
                "type": "VEC2",
            },
            {
                "bufferView": 3,
                "byteOffset": 0,
                "componentType": COMPONENT_UNSIGNED_INT,
                "count": index_count,
                "type": "SCALAR",
            },
        ],
        "bufferViews": [
            {
                "buffer": 0,
                "byteOffset": pos_offset,
                "byteLength": pos_bytes,
                "target": TARGET_ARRAY_BUFFER,
            },
            {
                "buffer": 0,
                "byteOffset": normal_offset,
                "byteLength": normal_bytes,
                "target": TARGET_ARRAY_BUFFER,
            },
            {
                "buffer": 0,
                "byteOffset": uv_offset,
                "byteLength": uv_bytes,
                "target": TARGET_ARRAY_BUFFER,
            },
            {
                "buffer": 0,
                "byteOffset": idx_offset,
                "byteLength": idx_bytes,
                "target": TARGET_ELEMENT_ARRAY_BUFFER,
            },
        ],
        "buffers": [{
            "byteLength": bin.len(),
        }],
    });

    let mut json_bytes = serde_json::to_vec(&doc).expect("glTF JSON serialization cannot fail");
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total_len);
    // 12-byte GLB header.
    glb.extend_from_slice(&GLB_MAGIC.to_le_bytes());
    glb.extend_from_slice(&GLB_VERSION.to_le_bytes());
    glb.extend_from_slice(&(total_len as u32).to_le_bytes());
    // JSON chunk.
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(&CHUNK_JSON.to_le_bytes());
    glb.extend_from_slice(&json_bytes);
    // BIN chunk.
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&CHUNK_BIN.to_le_bytes());
    glb.extend_from_slice(&bin);
    glb
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use gltf::material::AlphaMode;
    use rndr_core::Color;

    use crate::document::Look;
    use crate::form::{Corner, Form, Make, Sketch};
    use crate::Model;

    fn close(a: f32, b: f32, tol: f32) {
        assert!((a - b).abs() <= tol, "expected {b}, got {a}");
    }

    #[test]
    fn sketch_form_round_trips_through_glb_and_model_reader() {
        let sketch = Sketch {
            outline: [[-1.0, -0.5], [1.0, -0.5], [1.0, 0.5], [-1.0, 0.5]]
                .map(Corner::sharp)
                .to_vec(),
            holes: Vec::new(),
            make: Make::Standing,
            thick: 0.75,
            soft: 0.0,
        };
        let form = Form::new(sketch).unwrap();
        let color = Color {
            r: 0.8,
            g: 0.3,
            b: 0.2,
            a: 1.0,
        };
        let look = Look {
            glow: 0.4,
            opacity: 0.65,
            shine: 0.2,
            metallic: 0.85,
            roughness: Some(0.25),
            clearcoat: 0.0,
        };

        let glb = form.to_glb("BrassPlate", color, look);
        assert!(glb.starts_with(b"glTF"));
        assert_eq!(glb.len() % 4, 0);

        // Validate directly with the gltf crate.
        let parsed = gltf::Gltf::from_slice(&glb).expect("valid glTF 2.0 binary");
        assert_eq!(parsed.meshes().len(), 1);
        let mesh = parsed.meshes().next().unwrap();
        assert_eq!(mesh.name(), Some("BrassPlate"));
        let prim = mesh.primitives().next().unwrap();
        let blob = parsed.blob.as_deref().expect("BIN chunk present");
        let reader = prim.reader(|_| Some(blob));
        let positions: Vec<[f32; 3]> = reader.read_positions().expect("POSITION").collect();
        let normals: Vec<[f32; 3]> = reader.read_normals().expect("NORMAL").collect();
        let uvs: Vec<[f32; 2]> = reader
            .read_tex_coords(0)
            .expect("TEXCOORD_0")
            .into_f32()
            .collect();
        let indices: Vec<u32> = reader.read_indices().expect("indices").into_u32().collect();
        assert!(!positions.is_empty());
        assert_eq!(positions.len(), normals.len());
        assert_eq!(positions.len(), uvs.len());
        assert_eq!(indices.len() % 3, 0);
        assert!(!indices.is_empty());

        // Check exact accessor min/max bounds match form.size().
        let pos_acc = prim.get(&gltf::Semantic::Positions).unwrap();
        let min = pos_acc.min().expect("POSITION min required by glTF 2.0");
        let max = pos_acc.max().expect("POSITION max required by glTF 2.0");
        let min_v = Vec3::new(
            min[0].as_f64().unwrap() as f32,
            min[1].as_f64().unwrap() as f32,
            min[2].as_f64().unwrap() as f32,
        );
        let max_v = Vec3::new(
            max[0].as_f64().unwrap() as f32,
            max[1].as_f64().unwrap() as f32,
            max[2].as_f64().unwrap() as f32,
        );
        let extent = max_v - min_v;
        close(extent.x, form.size().x, 1e-4);
        close(extent.y, form.size().y, 1e-4);
        close(extent.z, form.size().z, 1e-4);

        // Check PBR metallic/roughness, emissive, and blend alphaMode.
        let mat = prim.material();
        let pbr = mat.pbr_metallic_roughness();
        close(pbr.metallic_factor(), 0.85, 1e-6);
        close(pbr.roughness_factor(), 0.25, 1e-6);
        close(pbr.base_color_factor()[3], 0.65, 1e-6);
        assert_eq!(mat.alpha_mode(), AlphaMode::Blend);
        assert!(mat.emissive_factor().iter().any(|&v| v > 0.0));

        // Round-trip through rndr_motion's own Model::read importer!
        let model = Model::read(glb).expect("Model::read parses exported GLB");
        close(model.size().x, form.size().x, 1e-4);
        close(model.size().y, form.size().y, 1e-4);
        close(model.size().z, form.size().z, 1e-4);
    }

    #[cfg(feature = "design")]
    #[test]
    fn bench_design_form_round_trips_through_glb_and_model_reader() {
        use crate::design::{Bench, Design, Flat, Spot, What};

        let mut design = Design::new(What::Pull {
            spot: Spot::LYING,
            drawing: Flat::rectangle(2.4, 1.2),
            range: [-0.8, 0.8],
            cuts: false,
        });
        design.add(What::Shell {
            thickness: 0.15,
            open: Vec::new(),
        });
        let built = Bench::default().build(&design, false).unwrap();
        assert_eq!(built.problems, []);

        let look = Look {
            metallic: 0.1,
            roughness: Some(0.6),
            ..Look::default()
        };
        let glb = built.form.to_glb("HollowBlock", Color::WHITE, look);
        let parsed = gltf::Gltf::from_slice(&glb).expect("valid glTF 2.0");
        let mat = parsed.materials().next().unwrap();
        assert_eq!(mat.alpha_mode(), AlphaMode::Opaque);
        close(mat.pbr_metallic_roughness().metallic_factor(), 0.1, 1e-6);
        close(mat.pbr_metallic_roughness().roughness_factor(), 0.6, 1e-6);
        assert_eq!(mat.emissive_factor(), [0.0, 0.0, 0.0]);

        let model = Model::read(glb).expect("Model::read parses design GLB");
        close(model.size().x, built.form.size().x, 1e-4);
        close(model.size().y, built.form.size().y, 1e-4);
        close(model.size().z, built.form.size().z, 1e-4);
    }
}
