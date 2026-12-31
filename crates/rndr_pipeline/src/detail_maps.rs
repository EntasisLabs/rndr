//! Named high-to-low bake maps embedded in a packaged `.glb`.
//!
//! Existing quality tiers leave these maps out so their GLB bytes stay unchanged.
//! When [`crate::BakeStageSpec::export_detail_maps`] is set, the packager appends
//! grayscale PNG images and records them on `materials[0].extras.rndr_bake_maps`.
//! Standard `occlusionTexture` carries the baked AO. The rndr viewport reads
//! `height` plus `parallax_scale` for asset parallax.

use serde_json::{json, Map, Value};

use crate::bake::BakedMeshMaps;
use crate::recipe::encode_rgba8_png;

const GLB_MAGIC: &[u8; 4] = b"glTF";
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;

/// Named bake-map contract consumed by materials, the viewport, and SDK loaders.
pub const RNDR_BAKE_MAPS_EXTRAS_KEY: &str = "rndr_bake_maps";

/// Embeds AO, cavity, curvature, height, and displacement maps into `glb`.
///
/// `displacement_range` is the peak absolute meters encoded as 0/255 (`0` picks
/// the bake's own peak). `parallax_scale` is written for the viewport (`0`
/// derives a conservative scale from the displacement range).
pub fn embed_bake_detail_maps(
    glb: &[u8],
    maps: &BakedMeshMaps,
    displacement_range: f32,
    parallax_scale: f32,
) -> Result<Vec<u8>, String> {
    if glb.len() < 20 || &glb[0..4] != GLB_MAGIC {
        return Err("detail-map embed requires a binary glTF 2.0 buffer".to_string());
    }
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    if 20 + json_len > glb.len() || &glb[16..20] != b"JSON" {
        return Err("detail-map embed found a malformed GLB JSON chunk".to_string());
    }
    let mut doc: Value = serde_json::from_slice(&glb[20..20 + json_len])
        .map_err(|err| format!("detail-map embed could not parse GLB JSON: {err}"))?;

    let bin_header = 20 + json_len;
    let mut bin = if bin_header + 8 <= glb.len() && &glb[bin_header + 4..bin_header + 8] == b"BIN\0"
    {
        let bin_len =
            u32::from_le_bytes(glb[bin_header..bin_header + 4].try_into().unwrap()) as usize;
        let bin_start = bin_header + 8;
        if bin_start + bin_len > glb.len() {
            return Err("detail-map embed found a truncated GLB BIN chunk".to_string());
        }
        glb[bin_start..bin_start + bin_len].to_vec()
    } else {
        Vec::new()
    };

    let range = if displacement_range.is_finite() && displacement_range > 0.0 {
        displacement_range
    } else {
        maps.max_abs_displacement()
    };
    let parallax = if parallax_scale.is_finite() && parallax_scale > 0.0 {
        parallax_scale.clamp(0.0, 0.12)
    } else {
        (range * 0.8).clamp(0.008, 0.08)
    };

    let ao_png = encode_rgba8_png(
        maps.width,
        maps.height,
        &BakedMeshMaps::grayscale_rgba8(&maps.ambient_occlusion),
    )?;
    let cavity = maps.cavity_channel();
    let cavity_png = encode_rgba8_png(
        maps.width,
        maps.height,
        &BakedMeshMaps::grayscale_rgba8(&cavity),
    )?;
    let curvature_png = encode_rgba8_png(
        maps.width,
        maps.height,
        &BakedMeshMaps::grayscale_rgba8(&maps.curvature),
    )?;
    let height_png = encode_rgba8_png(
        maps.width,
        maps.height,
        &BakedMeshMaps::grayscale_rgba8(&maps.height_field),
    )?;
    let displacement_png =
        encode_rgba8_png(maps.width, maps.height, &maps.displacement_rgba8(range))?;
    let sculpt_normal_png =
        encode_rgba8_png(maps.width, maps.height, &maps.tangent_normal_rgba8())?;

    let mut views = doc
        .get("bufferViews")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut images = doc
        .get("images")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut textures = doc
        .get("textures")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    if doc.get("samplers").and_then(Value::as_array).is_none() {
        doc["samplers"] = json!([{
            "magFilter": 9729,
            "minFilter": 9987,
            "wrapS": 10497,
            "wrapT": 10497,
        }]);
    }

    let mut push_png = |png: &[u8], name: &str| -> usize {
        let offset = bin.len();
        bin.extend_from_slice(png);
        bin.resize(bin.len().next_multiple_of(4), 0);
        views.push(json!({
            "buffer": 0,
            "byteOffset": offset,
            "byteLength": png.len(),
        }));
        let view_index = views.len() - 1;
        images.push(json!({
            "name": name,
            "bufferView": view_index,
            "mimeType": "image/png",
        }));
        let image_index = images.len() - 1;
        textures.push(json!({
            "name": name,
            "source": image_index,
            "sampler": 0,
        }));
        textures.len() - 1
    };

    let ao_tex = push_png(&ao_png, "rndr_ao");
    let cavity_tex = push_png(&cavity_png, "rndr_cavity");
    let curvature_tex = push_png(&curvature_png, "rndr_curvature");
    let height_tex = push_png(&height_png, "rndr_height");
    let displacement_tex = push_png(&displacement_png, "rndr_displacement");
    let sculpt_normal_tex = push_png(&sculpt_normal_png, "rndr_sculpt_normal");

    doc["bufferViews"] = Value::Array(views);
    doc["images"] = Value::Array(images);
    doc["textures"] = Value::Array(textures);
    doc["buffers"] = json!([{ "byteLength": bin.len() }]);

    let materials = doc
        .get_mut("materials")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "detail-map embed requires a glTF material".to_string())?;
    let material = materials
        .first_mut()
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "detail-map embed requires materials[0]".to_string())?;

    material.insert(
        "occlusionTexture".into(),
        json!({ "index": ao_tex, "strength": 1.0 }),
    );
    material.insert(
        "normalTexture".into(),
        json!({ "index": sculpt_normal_tex, "scale": 1.0 }),
    );

    let extras = material
        .entry("extras")
        .or_insert_with(|| Value::Object(Map::new()));
    if !extras.is_object() {
        *extras = Value::Object(Map::new());
    }
    extras
        .as_object_mut()
        .ok_or_else(|| "detail-map embed could not write material extras".to_string())?
        .insert(
        RNDR_BAKE_MAPS_EXTRAS_KEY.into(),
        json!({
            "ao": { "texture": ao_tex, "encoding": "0 occluded, 1 exposed" },
            "cavity": { "texture": cavity_tex, "encoding": "0 open, 1 deep cavity" },
            "curvature": { "texture": curvature_tex, "encoding": "0.5 flat, >0.5 convex, <0.5 concave" },
            "height": { "texture": height_tex, "encoding": "0.5 zero displacement" },
            "displacement": {
                "texture": displacement_tex,
                "encoding": "128 zero, 0/-range, 255/+range",
                "max_abs_meters": range,
            },
            "sculpt_normal": { "texture": sculpt_normal_tex, "encoding": "tangent-space n*0.5+0.5" },
            "parallax_scale": parallax,
        }),
    );

    rebuild_glb(&doc, &bin)
}

fn rebuild_glb(doc: &Value, bin: &[u8]) -> Result<Vec<u8>, String> {
    let mut json_bytes = serde_json::to_vec(doc)
        .map_err(|err| format!("detail-map embed could not serialize GLB JSON: {err}"))?;
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let mut bin_padded = bin.to_vec();
    while bin_padded.len() % 4 != 0 {
        bin_padded.push(0);
    }
    let total = 12 + 8 + json_bytes.len() + 8 + bin_padded.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(GLB_MAGIC);
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin_padded.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
    out.extend_from_slice(&bin_padded);
    Ok(out)
}
