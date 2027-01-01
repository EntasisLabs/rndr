//! Physically-based material parameters extracted from glTF materials.

use glam::{Vec2, Vec3, Vec4};

/// Dielectric reflectance at normal incidence ($F_0$), used when converting
/// `KHR_materials_pbrSpecularGlossiness` into metallic-roughness parameters.
const DIELECTRIC_SPECULAR: f32 = 0.04;

/// Default perceptual roughness when a primitive carries no glTF material.
const DEFAULT_ROUGHNESS: f32 = 0.85;

/// UV channel selection and `KHR_texture_transform` parameters for one PBR map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UvMap {
    /// UV set index (`0` or `1`).
    pub tex_coord: u32,
    /// UV translation offset.
    pub offset: Vec2,
    /// UV scale.
    pub scale: Vec2,
    /// UV rotation in radians (glTF convention).
    pub rotation: f32,
}

impl Default for UvMap {
    fn default() -> Self {
        Self {
            tex_coord: 0,
            offset: Vec2::ZERO,
            scale: Vec2::ONE,
            rotation: 0.0,
        }
    }
}

impl UvMap {
    fn from_info(
        tex_coord: u32,
        transform: Option<gltf::texture::TextureTransform<'_>>,
    ) -> Option<Self> {
        let mut map = Self {
            tex_coord,
            ..Self::default()
        };
        if let Some(t) = transform {
            if let Some(tc) = t.tex_coord() {
                map.tex_coord = tc;
            }
            let offset = Vec2::from(t.offset());
            let scale = Vec2::from(t.scale());
            let rot = t.rotation();
            if offset.is_finite() {
                map.offset = offset;
            }
            if scale.is_finite() {
                map.scale = scale;
            }
            if rot.is_finite() {
                map.rotation = rot;
            }
        }
        // Only TEXCOORD_0 and TEXCOORD_1 are supplied to the shader; skip higher sets
        // rather than sampling unrelated coordinates.
        (map.tex_coord <= 1).then_some(map)
    }
}

/// What light does in a material, beyond what the PBR parameters say. A file has it as
/// `rndr_stuff` in the `extras` of a material, which others pass over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stuff {
    /// It stays at the surface.
    #[default]
    Plain,
    /// It goes in, and comes out red.
    Skin,
    /// It shines across strands, which go the way of V.
    Hair,
    /// It is seen through something clear and wet.
    Eye,
    /// Fibres stand out from it.
    Cloth,
}

impl Stuff {
    fn read(material: &serde_json::Value) -> Self {
        let name = material.get("extras").and_then(|e| e.get("rndr_stuff"));
        match name.and_then(serde_json::Value::as_str) {
            Some("skin") => Self::Skin,
            Some("hair") => Self::Hair,
            Some("eye") => Self::Eye,
            Some("cloth") => Self::Cloth,
            _ => Self::Plain,
        }
    }

    /// The same number as in `viewport.wgsl`.
    #[cfg(feature = "viewport")]
    pub fn number(self) -> f32 {
        match self {
            Self::Plain => 0.0,
            Self::Skin => 1.0,
            Self::Hair => 2.0,
            Self::Eye => 3.0,
            Self::Cloth => 4.0,
        }
    }
}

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
    /// Index into [`super::Model::pictures`] for the baked height map (`extras.rndr_bake_maps.height`).
    pub height_texture: Option<usize>,
    /// Parallax offset scale in UV units (`extras.rndr_bake_maps.parallax_scale`).
    pub parallax_scale: f32,
    /// UV channel and transform for `[base, metallic_roughness, normal, occlusion, emissive]`.
    pub uv_maps: [UvMap; 5],
    /// Whether `KHR_materials_unlit` is active on this material.
    pub unlit: bool,
    /// What light does in it.
    pub stuff: Stuff,
    /// Clearcoat layer intensity in `[0.0, 1.0]` (`KHR_materials_clearcoat`).
    pub clearcoat_factor: f32,
    /// Clearcoat layer roughness in `[0.0, 1.0]` (`KHR_materials_clearcoat`).
    pub clearcoat_roughness: f32,
    /// Linear RGB sheen color factor (`KHR_materials_sheen`).
    pub sheen_color: [f32; 3],
    /// Sheen layer roughness in `[0.0, 1.0]` (`KHR_materials_sheen`).
    pub sheen_roughness: f32,
    /// Anisotropy strength in `[0.0, 1.0]` (`KHR_materials_anisotropy`).
    pub anisotropy_strength: f32,
    /// Anisotropy direction rotation in radians (`KHR_materials_anisotropy`).
    pub anisotropy_rotation: f32,
    /// Subsurface scattering strength in `[0.0, 1.0]` (`extras.rndr_subsurface`).
    pub subsurface_strength: f32,
    /// Linear RGB subsurface scatter color (`extras.rndr_subsurface`).
    pub subsurface_color: [f32; 3],
    /// Subsurface scatter distance in world meters (`extras.rndr_subsurface`).
    pub subsurface_extent: f32,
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
            height_texture: None,
            parallax_scale: 0.0,
            uv_maps: [UvMap::default(); 5],
            unlit: false,
            stuff: Stuff::Plain,
            clearcoat_factor: 0.0,
            clearcoat_roughness: 0.0,
            sheen_color: [0.0, 0.0, 0.0],
            sheen_roughness: 0.0,
            anisotropy_strength: 0.0,
            anisotropy_rotation: 0.0,
            subsurface_strength: 0.0,
            subsurface_color: [0.0, 0.0, 0.0],
            subsurface_extent: 0.0,
        }
    }
}

/// Raw glTF JSON fields not exposed by the typed `gltf` accessors.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RawMaterialInfo {
    /// Whether `pbrMetallicRoughness` explicitly specifies `metallicFactor` or `roughnessFactor`.
    pub explicit_mr: bool,
    /// Optional `KHR_texture_transform` on `normalTexture`.
    pub normal_xform: Option<UvMap>,
    /// Optional `KHR_texture_transform` on `occlusionTexture`.
    pub occlusion_xform: Option<UvMap>,
    /// What light does in it.
    pub stuff: Stuff,
    /// Clearcoat layer intensity (`KHR_materials_clearcoat.clearcoatFactor`).
    pub clearcoat_factor: f32,
    /// Clearcoat layer roughness (`KHR_materials_clearcoat.clearcoatRoughnessFactor`).
    pub clearcoat_roughness: f32,
    /// Linear RGB sheen color (`KHR_materials_sheen.sheenColorFactor`).
    pub sheen_color: [f32; 3],
    /// Sheen roughness (`KHR_materials_sheen.sheenRoughnessFactor`).
    pub sheen_roughness: f32,
    /// Anisotropy strength (`KHR_materials_anisotropy.anisotropyStrength`).
    pub anisotropy_strength: f32,
    /// Anisotropy rotation in radians (`KHR_materials_anisotropy.anisotropyRotation`).
    pub anisotropy_rotation: f32,
    /// Subsurface scattering strength (`extras.rndr_subsurface.strength`).
    pub subsurface_strength: f32,
    /// Linear RGB subsurface scatter color (`extras.rndr_subsurface.color`).
    pub subsurface_color: [f32; 3],
    /// Subsurface scatter distance in meters (`extras.rndr_subsurface.extent`).
    pub subsurface_extent: f32,
    /// Baked height-map texture index from `extras.rndr_bake_maps.height.texture`.
    pub height_texture: Option<usize>,
    /// Parallax scale from `extras.rndr_bake_maps.parallax_scale`.
    pub parallax_scale: f32,
}

fn json_uv_transform(tex_obj: Option<&serde_json::Value>, base_tex_coord: u32) -> Option<UvMap> {
    let ext = tex_obj?
        .get("extensions")?
        .get("KHR_texture_transform")?
        .as_object()?;
    let mut map = UvMap {
        tex_coord: ext
            .get("texCoord")
            .and_then(|v| v.as_u64())
            .map_or(base_tex_coord, |v| v as u32),
        ..UvMap::default()
    };
    if let Some(arr) = ext.get("offset").and_then(|v| v.as_array()) {
        if arr.len() >= 2 {
            let v = Vec2::new(
                arr[0].as_f64().unwrap_or(0.0) as f32,
                arr[1].as_f64().unwrap_or(0.0) as f32,
            );
            if v.is_finite() {
                map.offset = v;
            }
        }
    }
    if let Some(arr) = ext.get("scale").and_then(|v| v.as_array()) {
        if arr.len() >= 2 {
            let v = Vec2::new(
                arr[0].as_f64().unwrap_or(1.0) as f32,
                arr[1].as_f64().unwrap_or(1.0) as f32,
            );
            if v.is_finite() {
                map.scale = v;
            }
        }
    }
    if let Some(rot) = ext.get("rotation").and_then(|v| v.as_f64()) {
        let r = rot as f32;
        if r.is_finite() {
            map.rotation = r;
        }
    }
    Some(map)
}

fn json_unit(obj: &serde_json::Value, key: &str) -> f32 {
    obj.get(key)
        .and_then(serde_json::Value::as_f64)
        .map_or(0.0, |v| sanitize_unit(v as f32, 0.0))
}

fn json_unit_rgb(obj: &serde_json::Value, key: &str) -> [f32; 3] {
    let Some(arr) = obj.get(key).and_then(serde_json::Value::as_array) else {
        return [0.0, 0.0, 0.0];
    };
    if arr.len() < 3 {
        return [0.0, 0.0, 0.0];
    }
    let ch = |idx: usize| {
        arr[idx]
            .as_f64()
            .map_or(0.0, |v| sanitize_unit(v as f32, 0.0))
    };
    [ch(0), ch(1), ch(2)]
}

fn json_subsurface(extras: Option<&serde_json::Value>) -> (f32, [f32; 3], f32) {
    let Some(sss) = extras.and_then(|e| e.get("rndr_subsurface")) else {
        return (0.0, [0.0, 0.0, 0.0], 0.0);
    };
    let strength = json_unit(sss, "strength");
    let color = json_unit_rgb(sss, "color");
    let extent = sss
        .get("extent")
        .and_then(serde_json::Value::as_f64)
        .map(|v| v as f32)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    (strength, color, extent)
}

/// Inspects raw glTF/GLB JSON to extract fields not surfaced by `gltf`'s typed API
/// (explicit metallic/roughness presence, `KHR_texture_transform` on normal/occlusion maps,
/// `KHR_materials_clearcoat`, `KHR_materials_sheen`, `KHR_materials_anisotropy`,
/// and `extras.rndr_subsurface`).
pub(crate) fn raw_material_info(file: &[u8]) -> Vec<RawMaterialInfo> {
    let json_slice = if file.len() >= 20 && &file[0..4] == b"glTF" {
        let chunk_len = u32::from_le_bytes([file[12], file[13], file[14], file[15]]) as usize;
        let chunk_type = &file[16..20];
        if chunk_type == b"JSON" && 20 + chunk_len <= file.len() {
            &file[20..20 + chunk_len]
        } else {
            return Vec::new();
        }
    } else {
        file
    };
    let Ok(root) = serde_json::from_slice::<serde_json::Value>(json_slice) else {
        return Vec::new();
    };
    let Some(materials) = root.get("materials").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    materials
        .iter()
        .map(|mat| {
            let explicit_mr = mat
                .get("pbrMetallicRoughness")
                .and_then(|v| v.as_object())
                .is_some_and(|pbr| {
                    pbr.contains_key("metallicFactor") || pbr.contains_key("roughnessFactor")
                });
            let normal_obj = mat.get("normalTexture");
            let normal_tc = normal_obj
                .and_then(|v| v.get("texCoord"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            let occ_obj = mat.get("occlusionTexture");
            let occ_tc = occ_obj
                .and_then(|v| v.get("texCoord"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            let extensions = mat.get("extensions");
            let clearcoat = extensions.and_then(|e| e.get("KHR_materials_clearcoat"));
            let clearcoat_factor = clearcoat.map_or(0.0, |c| json_unit(c, "clearcoatFactor"));
            let clearcoat_roughness =
                clearcoat.map_or(0.0, |c| json_unit(c, "clearcoatRoughnessFactor"));
            let sheen = extensions.and_then(|e| e.get("KHR_materials_sheen"));
            let sheen_color =
                sheen.map_or([0.0, 0.0, 0.0], |s| json_unit_rgb(s, "sheenColorFactor"));
            let sheen_roughness = sheen.map_or(0.0, |s| json_unit(s, "sheenRoughnessFactor"));
            let aniso = extensions.and_then(|e| e.get("KHR_materials_anisotropy"));
            let anisotropy_strength = aniso.map_or(0.0, |a| json_unit(a, "anisotropyStrength"));
            let anisotropy_rotation = aniso
                .and_then(|a| a.get("anisotropyRotation"))
                .and_then(serde_json::Value::as_f64)
                .map_or(0.0, |v| sanitize_finite(v as f32, 0.0));
            let (subsurface_strength, subsurface_color, subsurface_extent) =
                json_subsurface(mat.get("extras"));
            let (height_texture, parallax_scale) =
                json_bake_maps(mat.get("extras"), root.get("textures"));
            RawMaterialInfo {
                explicit_mr,
                normal_xform: json_uv_transform(normal_obj, normal_tc),
                occlusion_xform: json_uv_transform(occ_obj, occ_tc),
                stuff: Stuff::read(mat),
                clearcoat_factor,
                clearcoat_roughness,
                sheen_color,
                sheen_roughness,
                anisotropy_strength,
                anisotropy_rotation,
                subsurface_strength,
                subsurface_color,
                subsurface_extent,
                height_texture,
                parallax_scale,
            }
        })
        .collect()
}

fn json_bake_maps(
    extras: Option<&serde_json::Value>,
    textures: Option<&serde_json::Value>,
) -> (Option<usize>, f32) {
    let Some(maps) = extras.and_then(|e| e.get("rndr_bake_maps")) else {
        return (None, 0.0);
    };
    let parallax = maps
        .get("parallax_scale")
        .and_then(serde_json::Value::as_f64)
        .map(|v| v as f32)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0)
        .clamp(0.0, 0.12);
    let Some(tex_index) = maps
        .get("height")
        .and_then(|h| h.get("texture"))
        .and_then(serde_json::Value::as_u64)
    else {
        return (None, parallax);
    };
    let image_index = textures
        .and_then(serde_json::Value::as_array)
        .and_then(|list| list.get(tex_index as usize))
        .and_then(|tex| tex.get("source"))
        .and_then(serde_json::Value::as_u64)
        .map(|v| v as usize);
    (image_index, parallax)
}

impl PbrMaterial {
    /// Extracts PBR parameters, per-map UV mappings, texture indices, and an optional
    /// converted base color (for `KHR_materials_pbrSpecularGlossiness`) from a glTF material.
    ///
    /// When the primitive has no explicit material (`material.index().is_none()`),
    /// returns [`Self::default()`] (matte dielectric with `metallic = 0.0`,
    /// `roughness = 0.85`).
    pub(crate) fn from_gltf(
        material: &gltf::Material<'_>,
        raw: RawMaterialInfo,
    ) -> (Self, Option<Vec4>) {
        if material.index().is_none() {
            return (Self::default(), None);
        }

        let mut uv_maps = [UvMap::default(); 5];
        let mut base_color_override = None;

        let (metallic, roughness, metallic_roughness_texture) = if let Some(sg) =
            material.pbr_specular_glossiness()
        {
            if let Some(info) = sg.diffuse_texture() {
                if let Some(map) = UvMap::from_info(info.tex_coord(), info.texture_transform()) {
                    uv_maps[0] = map;
                }
            }
            let diffuse = sg.diffuse_factor();
            let specular = sg.specular_factor();
            let (base_rgb, metallic, roughness) = spec_gloss_to_metallic_roughness(
                Vec3::new(diffuse[0], diffuse[1], diffuse[2]),
                Vec3::from(specular),
                sg.glossiness_factor(),
            );
            let alpha = sanitize_unit(diffuse[3], 1.0);
            base_color_override = Some(base_rgb.extend(alpha));
            (metallic, roughness, None)
        } else {
            let pbr = material.pbr_metallic_roughness();
            if let Some(info) = pbr.base_color_texture() {
                if let Some(map) = UvMap::from_info(info.tex_coord(), info.texture_transform()) {
                    uv_maps[0] = map;
                }
            }
            let mut metallic = sanitize_unit(pbr.metallic_factor(), 0.0);
            let mut roughness = sanitize_unit(pbr.roughness_factor(), DEFAULT_ROUGHNESS);
            let texture = pbr.metallic_roughness_texture().and_then(|info| {
                let map = UvMap::from_info(info.tex_coord(), info.texture_transform())?;
                uv_maps[1] = map;
                Some(info.texture().source().index())
            });
            // glTF defaults omitted metallicFactor & roughnessFactor both to 1.0;
            // apply a matte dielectric default only when neither factor was authored
            // in JSON and no metallicRoughnessTexture is bound.
            if !raw.explicit_mr && texture.is_none() && metallic >= 0.999 && roughness >= 0.999 {
                metallic = 0.0;
                roughness = DEFAULT_ROUGHNESS;
            }
            (metallic, roughness, texture)
        };

        let normal = material.normal_texture();
        let normal_scale = normal
            .as_ref()
            .map_or(1.0, |info| sanitize_finite(info.scale(), 1.0));
        let normal_texture = normal.and_then(|info| {
            let map = raw.normal_xform.unwrap_or(UvMap {
                tex_coord: info.tex_coord(),
                ..UvMap::default()
            });
            if map.tex_coord > 1 {
                return None;
            }
            uv_maps[2] = map;
            Some(info.texture().source().index())
        });

        let occlusion = material.occlusion_texture();
        let occlusion_strength = occlusion
            .as_ref()
            .map_or(1.0, |info| sanitize_unit(info.strength(), 1.0));
        let occlusion_texture = occlusion.and_then(|info| {
            let map = raw.occlusion_xform.unwrap_or(UvMap {
                tex_coord: info.tex_coord(),
                ..UvMap::default()
            });
            if map.tex_coord > 1 {
                return None;
            }
            uv_maps[3] = map;
            Some(info.texture().source().index())
        });

        let emissive_texture = material.emissive_texture().and_then(|info| {
            let map = UvMap::from_info(info.tex_coord(), info.texture_transform())?;
            uv_maps[4] = map;
            Some(info.texture().source().index())
        });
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

        let (subsurface_strength, subsurface_color, subsurface_extent) =
            if raw.subsurface_strength > 0.0
                || raw.subsurface_color != [0.0, 0.0, 0.0]
                || raw.subsurface_extent > 0.0
            {
                (
                    sanitize_unit(raw.subsurface_strength, 0.0),
                    raw.subsurface_color.map(|c| sanitize_unit(c, 0.0)),
                    if raw.subsurface_extent.is_finite() && raw.subsurface_extent > 0.0 {
                        raw.subsurface_extent
                    } else {
                        0.0
                    },
                )
            } else {
                let parsed = material.extras().as_ref().and_then(|raw_ext| {
                    serde_json::from_str::<serde_json::Value>(raw_ext.get()).ok()
                });
                json_subsurface(parsed.as_ref())
            };

        (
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
                height_texture: raw.height_texture,
                parallax_scale: raw.parallax_scale,
                uv_maps,
                unlit: material.unlit(),
                stuff: raw.stuff,
                clearcoat_factor: sanitize_unit(raw.clearcoat_factor, 0.0),
                clearcoat_roughness: sanitize_unit(raw.clearcoat_roughness, 0.0),
                sheen_color: raw.sheen_color.map(|c| sanitize_unit(c, 0.0)),
                sheen_roughness: sanitize_unit(raw.sheen_roughness, 0.0),
                anisotropy_strength: sanitize_unit(raw.anisotropy_strength, 0.0),
                anisotropy_rotation: sanitize_finite(raw.anisotropy_rotation, 0.0),
                subsurface_strength,
                subsurface_color,
                subsurface_extent,
            },
            base_color_override,
        )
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

/// Converts Khronos `KHR_materials_pbrSpecularGlossiness` diffuse + specular +
/// glossiness factors into equivalent `(base_color, metallic, roughness)`.
fn spec_gloss_to_metallic_roughness(
    diffuse: Vec3,
    specular: Vec3,
    glossiness: f32,
) -> (Vec3, f32, f32) {
    let diffuse = if diffuse.is_finite() {
        diffuse.clamp(Vec3::ZERO, Vec3::ONE)
    } else {
        Vec3::ONE
    };
    let specular = if specular.is_finite() {
        specular.clamp(Vec3::ZERO, Vec3::ONE)
    } else {
        Vec3::splat(DIELECTRIC_SPECULAR)
    };
    let metallic = metallic_from_spec_gloss(diffuse, specular);
    let roughness = (1.0 - sanitize_unit(glossiness, 1.0 - DEFAULT_ROUGHNESS)).clamp(0.0, 1.0);
    let one_minus_specular = 1.0 - specular.max_element();
    let base_from_diffuse =
        diffuse * (one_minus_specular / ((1.0 - DIELECTRIC_SPECULAR) * (1.0 - metallic).max(1e-6)));
    let base_from_specular =
        (specular - Vec3::splat(DIELECTRIC_SPECULAR * (1.0 - metallic))) / metallic.max(1e-6);
    let base_color = base_from_diffuse
        .lerp(base_from_specular, metallic * metallic)
        .clamp(Vec3::ZERO, Vec3::ONE);
    (base_color, metallic, roughness)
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
        // Gold specular color must be carried into Piece::color rather than staying black (250-12).
        assert!(
            model.pieces[0]
                .color
                .truncate()
                .abs_diff_eq(Vec3::new(1.0, 0.78, 0.34), 1e-3),
            "gold base color={:?}",
            model.pieces[0].color
        );
    }

    #[test]
    fn explicit_full_metallic_roughness_is_preserved_while_omitted_uses_default() {
        // Explicit (1.0, 1.0) must survive round-trip (250-14).
        let explicit = json!({
            "pbrMetallicRoughness": {
                "baseColorFactor": [0.8, 0.7, 0.6, 1.0],
                "metallicFactor": 1.0,
                "roughnessFactor": 1.0
            }
        });
        let model = Model::read(build_glb(Some(explicit), 0, &[])).unwrap();
        assert!((model.pieces[0].pbr.metallic - 1.0).abs() < 1e-6);
        assert!((model.pieces[0].pbr.roughness - 1.0).abs() < 1e-6);

        // Omitted factors still default to matte dielectric (0.0, 0.85).
        let omitted = json!({
            "pbrMetallicRoughness": {
                "baseColorFactor": [0.8, 0.7, 0.6, 1.0]
            }
        });
        let model = Model::read(build_glb(Some(omitted), 0, &[])).unwrap();
        assert!((model.pieces[0].pbr.metallic - 0.0).abs() < 1e-6);
        assert!((model.pieces[0].pbr.roughness - 0.85).abs() < 1e-6);
    }

    #[test]
    fn secondary_maps_preserve_tex_coord_and_texture_transform() {
        let material = json!({
            "pbrMetallicRoughness": {
                "baseColorTexture": { "index": 0, "texCoord": 0 }
            },
            "occlusionTexture": {
                "index": 1,
                "texCoord": 1,
                "extensions": {
                    "KHR_texture_transform": {
                        "offset": [0.25, 0.5],
                        "scale": [2.0, 3.0],
                        "rotation": 0.5
                    }
                }
            },
            "normalTexture": {
                "index": 2,
                "texCoord": 2
            }
        });
        let model = Model::read(build_glb(Some(material), 3, &["KHR_texture_transform"])).unwrap();
        let pbr = &model.pieces[0].pbr;
        assert_eq!(pbr.uv_maps[0].tex_coord, 0);
        assert_eq!(pbr.occlusion_texture, Some(1));
        assert_eq!(pbr.uv_maps[3].tex_coord, 1);
        assert_eq!(pbr.uv_maps[3].offset, glam::Vec2::new(0.25, 0.5));
        assert_eq!(pbr.uv_maps[3].scale, glam::Vec2::new(2.0, 3.0));
        assert!((pbr.uv_maps[3].rotation - 0.5).abs() < 1e-6);
        // Unsupported texCoord >= 2 is skipped instead of sampling wrong UVs.
        assert_eq!(pbr.normal_texture, None);
    }

    #[test]
    fn alpha_blend_material_preserves_low_opacity_without_cutoff() {
        let material = json!({
            "pbrMetallicRoughness": {
                "baseColorFactor": [1.0, 1.0, 1.0, 0.4]
            },
            "alphaMode": "BLEND"
        });
        let model = Model::read(build_glb(Some(material), 0, &[])).unwrap();
        let piece = &model.pieces[0];
        assert!(piece.blend);
        assert_eq!(piece.cutoff, 0.0);
        assert!((piece.color.w - 0.4).abs() < 1e-6);
    }

    #[test]
    fn parses_clearcoat_sheen_anisotropy_and_subsurface_extensions() {
        let material = json!({
            "pbrMetallicRoughness": {
                "baseColorFactor": [0.8, 0.7, 0.6, 1.0],
                "metallicFactor": 0.1,
                "roughnessFactor": 0.4
            },
            "extensions": {
                "KHR_materials_clearcoat": {
                    "clearcoatFactor": 0.85,
                    "clearcoatRoughnessFactor": 0.12
                },
                "KHR_materials_sheen": {
                    "sheenColorFactor": [0.9, 0.5, 0.25],
                    "sheenRoughnessFactor": 0.6
                },
                "KHR_materials_anisotropy": {
                    "anisotropyStrength": 0.7,
                    "anisotropyRotation": -0.785
                }
            },
            "extras": {
                "rndr_stuff": "skin",
                "rndr_subsurface": {
                    "strength": 0.55,
                    "color": [0.95, 0.2, 0.1],
                    "extent": 0.025
                }
            }
        });
        let glb = build_glb(
            Some(material),
            0,
            &[
                "KHR_materials_clearcoat",
                "KHR_materials_sheen",
                "KHR_materials_anisotropy",
            ],
        );
        let model = Model::read(glb).unwrap();
        let pbr = &model.pieces[0].pbr;

        assert!((pbr.clearcoat_factor - 0.85).abs() < 1e-6);
        assert!((pbr.clearcoat_roughness - 0.12).abs() < 1e-6);
        assert!((pbr.sheen_color[0] - 0.9).abs() < 1e-6);
        assert!((pbr.sheen_color[1] - 0.5).abs() < 1e-6);
        assert!((pbr.sheen_color[2] - 0.25).abs() < 1e-6);
        assert!((pbr.sheen_roughness - 0.6).abs() < 1e-6);
        assert!((pbr.anisotropy_strength - 0.7).abs() < 1e-6);
        assert!((pbr.anisotropy_rotation - (-0.785)).abs() < 1e-6);
        assert_eq!(pbr.stuff, super::Stuff::Skin);
        assert!((pbr.subsurface_strength - 0.55).abs() < 1e-6);
        assert!((pbr.subsurface_color[0] - 0.95).abs() < 1e-6);
        assert!((pbr.subsurface_color[1] - 0.2).abs() < 1e-6);
        assert!((pbr.subsurface_color[2] - 0.1).abs() < 1e-6);
        assert!((pbr.subsurface_extent - 0.025).abs() < 1e-6);
    }

    #[test]
    fn default_and_out_of_range_pbr_extensions_are_sanitized() {
        // Default material has all advanced extensions zeroed.
        let default_pbr = PbrMaterial::default();
        assert_eq!(default_pbr.clearcoat_factor, 0.0);
        assert_eq!(default_pbr.clearcoat_roughness, 0.0);
        assert_eq!(default_pbr.sheen_color, [0.0, 0.0, 0.0]);
        assert_eq!(default_pbr.sheen_roughness, 0.0);
        assert_eq!(default_pbr.anisotropy_strength, 0.0);
        assert_eq!(default_pbr.anisotropy_rotation, 0.0);
        assert_eq!(default_pbr.subsurface_strength, 0.0);
        assert_eq!(default_pbr.subsurface_color, [0.0, 0.0, 0.0]);
        assert_eq!(default_pbr.subsurface_extent, 0.0);

        // Out-of-range values are clamped cleanly.
        let clamped = json!({
            "pbrMetallicRoughness": {
                "metallicFactor": 0.0,
                "roughnessFactor": 0.5
            },
            "extensions": {
                "KHR_materials_clearcoat": {
                    "clearcoatFactor": 2.5,
                    "clearcoatRoughnessFactor": -0.3
                },
                "KHR_materials_sheen": {
                    "sheenColorFactor": [1.5, -0.2, 0.5],
                    "sheenRoughnessFactor": 3.0
                },
                "KHR_materials_anisotropy": {
                    "anisotropyStrength": 4.0,
                    "anisotropyRotation": 5.5
                }
            },
            "extras": {
                "rndr_subsurface": {
                    "strength": -1.0,
                    "color": [2.0, 0.5, -0.1],
                    "extent": -0.5
                }
            }
        });
        let model = Model::read(build_glb(Some(clamped), 0, &[])).unwrap();
        let pbr = &model.pieces[0].pbr;
        assert_eq!(pbr.clearcoat_factor, 1.0);
        assert_eq!(pbr.clearcoat_roughness, 0.0);
        assert_eq!(pbr.sheen_color, [1.0, 0.0, 0.5]);
        assert_eq!(pbr.sheen_roughness, 1.0);
        assert_eq!(pbr.anisotropy_strength, 1.0);
        assert!((pbr.anisotropy_rotation - 5.5).abs() < 1e-5);
        assert_eq!(pbr.subsurface_strength, 0.0);
        assert_eq!(pbr.subsurface_color, [1.0, 0.5, 0.0]);
        assert_eq!(pbr.subsurface_extent, 0.0);
    }
}
