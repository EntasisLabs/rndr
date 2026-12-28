//! Physically-based material parameters extracted from glTF materials.

use glam::Vec3;

/// Dielectric reflectance at normal incidence ($F_0$), used when converting
/// `KHR_materials_pbrSpecularGlossiness` into metallic-roughness parameters.
const DIELECTRIC_SPECULAR: f32 = 0.04;

/// Default perceptual roughness when a primitive carries no glTF material.
const DEFAULT_ROUGHNESS: f32 = 0.85;

/// Physically-based metallic-roughness material parameters and texture indices
/// (into [`super::Model::pictures`]) for a single mesh piece.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PbrMaterial {
    /// Metallic factor in `[0.0, 1.0]`.
    pub metallic: f32,
    /// Perceptual roughness factor in `[0.0, 1.0]`.
    pub roughness: f32,
    /// Scalar multiplier applied to the XY components of the normal map.
    pub normal_scale: f32,
    /// Scalar multiplier controlling ambient occlusion texture strength in `[0.0, 1.0]`.
    pub occlusion_strength: f32,
    /// Linear emissive radiance (`emissiveFactor * emissiveStrength`).
    pub emissive_factor: Vec3,
    /// Index into [`super::Model::pictures`] for the metallic-roughness map
    /// (G = roughness, B = metallic).
    pub metallic_roughness_texture: Option<usize>,
    /// Index into [`super::Model::pictures`] for the tangent-space normal map.
    pub normal_texture: Option<usize>,
    /// Index into [`super::Model::pictures`] for the ambient occlusion map (R channel).
    pub occlusion_texture: Option<usize>,
    /// Index into [`super::Model::pictures`] for the emissive map (sRGB).
    pub emissive_texture: Option<usize>,
    /// Whether `KHR_materials_unlit` is active on this material.
    pub unlit: bool,
}

impl Default for PbrMaterial {
    fn default() -> Self {
        Self {
            metallic: 0.0,
            roughness: DEFAULT_ROUGHNESS,
            normal_scale: 1.0,
            occlusion_strength: 1.0,
            emissive_factor: Vec3::ZERO,
            metallic_roughness_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            emissive_texture: None,
            unlit: false,
        }
    }
}

impl PbrMaterial {
    /// Extracts PBR parameters and texture indices from a glTF material.
    ///
    /// When the primitive has no explicit material (`material.index().is_none()`),
    /// returns [`Self::default()`] (matte dielectric with `metallic = 0.0`,
    /// `roughness = 0.85`).
    pub(crate) fn from_gltf(material: &gltf::Material<'_>) -> Self {
        if material.index().is_none() {
            return Self::default();
        }

        let (metallic, roughness, metallic_roughness_texture) =
            if let Some(sg) = material.pbr_specular_glossiness() {
                let diffuse = sg.diffuse_factor();
                let specular = sg.specular_factor();
                let metallic = metallic_from_spec_gloss(
                    Vec3::new(diffuse[0], diffuse[1], diffuse[2]),
                    Vec3::from(specular),
                );
                let gloss = sanitize_unit(sg.glossiness_factor(), 1.0 - DEFAULT_ROUGHNESS);
                (metallic, (1.0 - gloss).clamp(0.0, 1.0), None)
            } else {
                let pbr = material.pbr_metallic_roughness();
                let mut metallic = sanitize_unit(pbr.metallic_factor(), 0.0);
                let mut roughness = sanitize_unit(pbr.roughness_factor(), DEFAULT_ROUGHNESS);
                let texture = pbr
                    .metallic_roughness_texture()
                    .map(|info| info.texture().source().index());
                // glTF defaults omitted metallicFactor & roughnessFactor both to 1.0;
                // an untextured (1.0, 1.0) material is almost always a basic diffuse color
                // definition (e.g. only baseColorFactor set), not rough black-ish metal.
                if texture.is_none() && metallic >= 0.999 && roughness >= 0.999 {
                    metallic = 0.0;
                    roughness = DEFAULT_ROUGHNESS;
                }
                (metallic, roughness, texture)
            };

        let normal = material.normal_texture();
        let normal_scale = normal
            .as_ref()
            .map_or(1.0, |info| sanitize_finite(info.scale(), 1.0));
        let normal_texture = normal.map(|info| info.texture().source().index());

        let occlusion = material.occlusion_texture();
        let occlusion_strength = occlusion
            .as_ref()
            .map_or(1.0, |info| sanitize_unit(info.strength(), 1.0));
        let occlusion_texture = occlusion.map(|info| info.texture().source().index());

        let emissive_texture = material
            .emissive_texture()
            .map(|info| info.texture().source().index());
        let emissive_strength = material
            .emissive_strength()
            .filter(|s| s.is_finite() && *s >= 0.0)
            .unwrap_or(1.0);
        let emissive_raw = Vec3::from(material.emissive_factor());
        let emissive_factor = if emissive_raw.is_finite() {
            emissive_raw.max(Vec3::ZERO) * emissive_strength
        } else {
            Vec3::ZERO
        };

        Self {
            metallic,
            roughness,
            normal_scale,
            occlusion_strength,
            emissive_factor,
            metallic_roughness_texture,
            normal_texture,
            occlusion_texture,
            emissive_texture,
            unlit: material.unlit(),
        }
    }
}

fn sanitize_unit(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

fn sanitize_finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

/// Converts Khronos `KHR_materials_pbrSpecularGlossiness` diffuse + specular
/// factors into an equivalent scalar metallic factor in `[0.0, 1.0]`.
fn metallic_from_spec_gloss(diffuse: Vec3, specular: Vec3) -> f32 {
    if !diffuse.is_finite() || !specular.is_finite() {
        return 0.0;
    }
    let diffuse = diffuse.clamp(Vec3::ZERO, Vec3::ONE);
    let specular = specular.clamp(Vec3::ZERO, Vec3::ONE);
    let max_specular = specular.max_element();
    let one_minus_specular = 1.0 - max_specular;
    let diffuse_brightness = perceived_brightness(diffuse);
    let specular_brightness = perceived_brightness(specular);
    if specular_brightness < DIELECTRIC_SPECULAR {
        return 0.0;
    }
    let a = DIELECTRIC_SPECULAR;
    let b = diffuse_brightness * one_minus_specular / (1.0 - DIELECTRIC_SPECULAR)
        + specular_brightness
        - 2.0 * DIELECTRIC_SPECULAR;
    let c = DIELECTRIC_SPECULAR - specular_brightness;
    let discriminant = (b * b - 4.0 * a * c).max(0.0);
    ((-b + discriminant.sqrt()) / (2.0 * a)).clamp(0.0, 1.0)
}

fn perceived_brightness(color: Vec3) -> f32 {
    (0.299 * color.x * color.x + 0.587 * color.y * color.y + 0.114 * color.z * color.z).sqrt()
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use serde_json::{json, Value};

    use super::PbrMaterial;
    use crate::model::Model;

    /// Builds a minimal valid binary `.glb` containing one triangle and optional
    /// material / image definitions.
    fn build_glb(material: Option<Value>, image_count: usize, extensions_used: &[&str]) -> Vec<u8> {
        let positions: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let uvs: [[f32; 2]; 3] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];

        let mut bin = Vec::new();
        let pos_offset = bin.len();
        for p in positions {
            for f in p {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        let pos_len = bin.len() - pos_offset;

        let uv_offset = bin.len();
        for uv in uvs {
            for f in uv {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        let uv_len = bin.len() - uv_offset;

        let mut buffer_views = vec![
            json!({ "buffer": 0, "byteOffset": pos_offset, "byteLength": pos_len }),
            json!({ "buffer": 0, "byteOffset": uv_offset, "byteLength": uv_len }),
        ];

        // Embed a tiny distinct payload for each image so Model::pictures populates every index.
        let mut images = Vec::new();
        let mut textures = Vec::new();
        for i in 0..image_count {
            let offset = bin.len();
            let payload = [0x89u8, b'P', b'N', b'G', i as u8, 0, 0, 0];
            bin.extend_from_slice(&payload);
            let view_index = buffer_views.len();
            buffer_views.push(json!({
                "buffer": 0,
                "byteOffset": offset,
                "byteLength": payload.len()
            }));
            images.push(json!({
                "bufferView": view_index,
                "mimeType": "image/png"
            }));
            textures.push(json!({ "source": i }));
        }

        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }

        let mut primitive = json!({
            "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }
        });
        if material.is_some() {
            primitive["material"] = json!(0);
        }

        let mut root = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [primitive] }],
            "accessors": [
                {
                    "bufferView": 0,
                    "componentType": 5126,
                    "count": 3,
                    "type": "VEC3",
                    "min": [0.0, 0.0, 0.0],
                    "max": [1.0, 1.0, 0.0]
                },
                {
                    "bufferView": 1,
                    "componentType": 5126,
                    "count": 3,
                    "type": "VEC2"
                }
            ],
            "bufferViews": buffer_views,
            "buffers": [{ "byteLength": bin.len() }]
        });

        if let Some(mat) = material {
            root["materials"] = json!([mat]);
        }
        if !images.is_empty() {
            root["images"] = Value::Array(images);
            root["textures"] = Value::Array(textures);
        }
        if !extensions_used.is_empty() {
            root["extensionsUsed"] = json!(extensions_used);
        }

        pack_glb(&root, &bin)
    }

    fn pack_glb(root: &Value, bin: &[u8]) -> Vec<u8> {
        let mut json_bytes = root.to_string().into_bytes();
        while !json_bytes.len().is_multiple_of(4) {
            json_bytes.push(b' ');
        }
        let mut bin_padded = bin.to_vec();
        while !bin_padded.len().is_multiple_of(4) {
            bin_padded.push(0);
        }
        let total = 12 + 8 + json_bytes.len() + 8 + bin_padded.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes()); // JSON
        out.extend_from_slice(&json_bytes);
        out.extend_from_slice(&(bin_padded.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes()); // BIN\0
        out.extend_from_slice(&bin_padded);
        out
    }

    #[test]
    fn no_material_uses_default_matte_dielectric() {
        let glb = build_glb(None, 0, &[]);
        let model = Model::read(glb).unwrap();
        assert_eq!(model.pieces.len(), 1);
        assert_eq!(model.pieces[0].pbr, PbrMaterial::default());
        assert_eq!(model.pieces[0].pbr.metallic, 0.0);
        assert_eq!(model.pieces[0].pbr.roughness, 0.85);
        assert_eq!(model.pieces[0].pbr.normal_scale, 1.0);
        assert_eq!(model.pieces[0].pbr.occlusion_strength, 1.0);
        assert_eq!(model.pieces[0].pbr.emissive_factor, Vec3::ZERO);
        assert!(!model.pieces[0].pbr.unlit);
    }

    #[test]
    fn extracts_full_pbr_metallic_roughness_and_textures() {
        let material = json!({
            "pbrMetallicRoughness": {
                "baseColorFactor": [0.9, 0.8, 0.7, 1.0],
                "baseColorTexture": { "index": 0 },
                "metallicFactor": 0.75,
                "roughnessFactor": 0.35,
                "metallicRoughnessTexture": { "index": 1 }
            },
            "normalTexture": { "index": 2, "scale": 0.65 },
            "occlusionTexture": { "index": 3, "strength": 0.4 },
            "emissiveTexture": { "index": 4 },
            "emissiveFactor": [0.5, 0.25, 1.0],
            "extensions": {
                "KHR_materials_emissive_strength": { "emissiveStrength": 3.0 }
            }
        });
        let glb = build_glb(Some(material), 5, &["KHR_materials_emissive_strength"]);
        let model = Model::read(glb).unwrap();
        let piece = &model.pieces[0];

        assert_eq!(piece.picture, Some(0));
        assert_eq!(model.pictures.len(), 5);
        assert!((piece.pbr.metallic - 0.75).abs() < 1e-6);
        assert!((piece.pbr.roughness - 0.35).abs() < 1e-6);
        assert!((piece.pbr.normal_scale - 0.65).abs() < 1e-6);
        assert!((piece.pbr.occlusion_strength - 0.4).abs() < 1e-6);
        assert!(piece
            .pbr
            .emissive_factor
            .abs_diff_eq(Vec3::new(1.5, 0.75, 3.0), 1e-5));
        assert_eq!(piece.pbr.metallic_roughness_texture, Some(1));
        assert_eq!(piece.pbr.normal_texture, Some(2));
        assert_eq!(piece.pbr.occlusion_texture, Some(3));
        assert_eq!(piece.pbr.emissive_texture, Some(4));
        assert!(!piece.pbr.unlit);
    }

    #[test]
    fn emissive_factor_without_strength_extension_and_unlit() {
        let material = json!({
            "pbrMetallicRoughness": {
                "metallicFactor": 0.1,
                "roughnessFactor": 0.6
            },
            "emissiveFactor": [0.2, 0.4, 0.6],
            "extensions": {
                "KHR_materials_unlit": {}
            }
        });
        let glb = build_glb(Some(material), 0, &["KHR_materials_unlit"]);
        let model = Model::read(glb).unwrap();
        let pbr = &model.pieces[0].pbr;

        assert!((pbr.metallic - 0.1).abs() < 1e-6);
        assert!((pbr.roughness - 0.6).abs() < 1e-6);
        assert!(pbr
            .emissive_factor
            .abs_diff_eq(Vec3::new(0.2, 0.4, 0.6), 1e-6));
        assert!(pbr.unlit);
        assert_eq!(pbr.metallic_roughness_texture, None);
        assert_eq!(pbr.normal_texture, None);
        assert_eq!(pbr.occlusion_texture, None);
        assert_eq!(pbr.emissive_texture, None);
    }

    #[test]
    fn specular_glossiness_derives_metallic_and_roughness() {
        // Dielectric spec-gloss
        let dielectric = json!({
            "normalTexture": { "index": 0, "scale": 1.25 },
            "occlusionTexture": { "index": 1, "strength": 0.8 },
            "emissiveFactor": [0.1, 0.2, 0.3],
            "extensions": {
                "KHR_materials_pbrSpecularGlossiness": {
                    "diffuseFactor": [0.8, 0.2, 0.1, 1.0],
                    "specularFactor": [0.04, 0.04, 0.04],
                    "glossinessFactor": 0.3
                }
            }
        });
        let model = Model::read(build_glb(
            Some(dielectric),
            2,
            &["KHR_materials_pbrSpecularGlossiness"],
        ))
        .unwrap();
        let pbr = &model.pieces[0].pbr;
        assert!(pbr.metallic.abs() < 1e-5, "metallic={}", pbr.metallic);
        assert!(
            (pbr.roughness - 0.7).abs() < 1e-5,
            "roughness={}",
            pbr.roughness
        );
        assert_eq!(pbr.normal_texture, Some(0));
        assert!((pbr.normal_scale - 1.25).abs() < 1e-5);
        assert_eq!(pbr.occlusion_texture, Some(1));
        assert!((pbr.occlusion_strength - 0.8).abs() < 1e-5);
        assert!(pbr
            .emissive_factor
            .abs_diff_eq(Vec3::new(0.1, 0.2, 0.3), 1e-5));
        assert_eq!(pbr.metallic_roughness_texture, None);

        // Metallic spec-gloss (gold-like)
        let metal = json!({
            "extensions": {
                "KHR_materials_pbrSpecularGlossiness": {
                    "diffuseFactor": [0.0, 0.0, 0.0, 1.0],
                    "specularFactor": [1.0, 0.78, 0.34],
                    "glossinessFactor": 0.9
                }
            }
        });
        let model = Model::read(build_glb(
            Some(metal),
            0,
            &["KHR_materials_pbrSpecularGlossiness"],
        ))
        .unwrap();
        let pbr = &model.pieces[0].pbr;
        assert!(
            (pbr.metallic - 1.0).abs() < 1e-5,
            "metallic={}",
            pbr.metallic
        );
        assert!(
            (pbr.roughness - 0.1).abs() < 1e-5,
            "roughness={}",
            pbr.roughness
        );
    }
}
