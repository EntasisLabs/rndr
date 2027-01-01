//! Headless PBR shaderball preview renderer, analytical shaderball geometry
//! mask generator, material presets, hierarchical [`rndr_motion::MaterialGraph`]
//! auto-layout engine, and live 3D Vulkan Finish Review mesh/GLB builders.

use std::f32::consts::PI;
use std::sync::Arc;

use glam::{Quat, Vec2, Vec3};
use rndr_character::{Maps, Picture};
use rndr_core::Rect;
use rndr_motion::{
    BakedPbrMaps, Cube, Floor, GeometryMasks, Light, LocalLight, Look, Model, OrbitCamera,
    PostProcess, Project, Scene3d, Shape, Sky, SkyKind, ViewMode,
};
use rndr_pipeline::{
    bake_high_to_low, extract_surface_nets, unwrap_and_pack_uvs, AssemblyNode, BakeConfig,
    BakeTriMesh, BakedMeshMaps, BoneSpec, CreatureBaseMesh, CreatureBuilder, CreatureMaterialSpec,
    EdgeId, FaceId, HalfEdgeMesh, KitbashAssembly, KitbashPart, LayerSurface, LinearRgb,
    MaterialLayer, MaterialStack, SdfBoolOp, SdfField, SdfPrimitive, SkeletonTemplate, SmartMask,
    SparseSdfGrid, StackBlendMode, UvUnwrapConfig,
};

use crate::style::viewport3d as vp3d;

/// Default square texture resolution used when baking shaderball geometry masks
/// and PBR maps inside the interactive Material Studio.
pub const DEFAULT_BAKE_SIZE: u32 = 256;

/// Curated production PBR material presets inspectable in the Material Studio
/// and 3D Finish Review workstation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaterialPreset {
    /// Faceted anodized cobalt `AXLE_07` bodywork with 7 finish layers
    /// (`Base Cobalt Coating`, `Coating Variation`, `Chamfer Rub`,
    /// `Recess Buildup`, `Hub Tarnish`, `Fine Scuffs`, `Tread Dust`).
    CobaltAxleMech,
    /// Dark-fantasy ossified creature flesh with muscle striation, necrotic
    /// crevice grime, venous subsurface undertone, and bleached bone crests.
    OssifiedBruteFlesh,
    /// Weathered tactical mecha armor with painted base, recess rust/grime,
    /// metallic chamfer edge wear, chipped paint flakes, and worn stencil decal.
    #[default]
    WornRobotArmor,
    /// Organic creature hide with mottled base, triplanar pores, cavity
    /// darkening, warm subsurface thin membranes, and convex ridge highlights.
    OrganicCreatureHide,
    /// Tactical woven cloth with warp/weft thread relief, chamfer edge fray,
    /// lower-elevation mud splash, recess dirt, and upward crown studio dust.
    TacticalWovenCloth,
}

impl MaterialPreset {
    /// All built-in studio material presets in display order.
    pub const ALL: [Self; 5] = [
        Self::CobaltAxleMech,
        Self::OssifiedBruteFlesh,
        Self::WornRobotArmor,
        Self::OrganicCreatureHide,
        Self::TacticalWovenCloth,
    ];

    /// CLI and serialization slug (`"axle"`, `"brute"`, `"robot"`, `"creature"`, `"cloth"`).
    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::CobaltAxleMech => "axle",
            Self::OssifiedBruteFlesh => "brute",
            Self::WornRobotArmor => "robot",
            Self::OrganicCreatureHide => "creature",
            Self::TacticalWovenCloth => "cloth",
        }
    }

    /// Parse a CLI or config preset slug case-insensitively.
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "axle" | "axle_07" | "axle07" | "cobalt" | "cobalt_axle_mech" => {
                Some(Self::CobaltAxleMech)
            }
            "brute" | "ossified" | "flesh" | "ossified_brute_flesh" => {
                Some(Self::OssifiedBruteFlesh)
            }
            "robot" | "armor" | "mecha" | "worn_robot_armor" => Some(Self::WornRobotArmor),
            "creature" | "hide" | "organic" | "skin" | "organic_creature_hide" => {
                Some(Self::OrganicCreatureHide)
            }
            "cloth" | "fabric" | "weave" | "tactical" | "tactical_woven_cloth" => {
                Some(Self::TacticalWovenCloth)
            }
            _ => None,
        }
    }

    /// Full human-readable display name for headers and telemetry.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CobaltAxleMech => "AXLE_07 Cobalt Armor",
            Self::OssifiedBruteFlesh => "Ossified Brute Flesh",
            Self::WornRobotArmor => "Worn Robot Armor",
            Self::OrganicCreatureHide => "Organic Creature Hide",
            Self::TacticalWovenCloth => "Tactical Woven Cloth",
        }
    }

    /// Compact button label for header preset pills.
    #[inline]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::CobaltAxleMech => "AXLE_07",
            Self::OssifiedBruteFlesh => "BRUTE",
            Self::WornRobotArmor => "ROBOT",
            Self::OrganicCreatureHide => "CREATURE",
            Self::TacticalWovenCloth => "CLOTH",
        }
    }

    /// Return the 3D hero mesh archetype paired with this preset in Finish Review mode.
    #[inline]
    pub const fn review_mesh_kind(self) -> ReviewMeshKind {
        match self {
            Self::OssifiedBruteFlesh | Self::OrganicCreatureHide => ReviewMeshKind::OssifiedBrute,
            Self::CobaltAxleMech | Self::WornRobotArmor | Self::TacticalWovenCloth => {
                ReviewMeshKind::AxleMech
            }
        }
    }

    /// Return the next preset in cyclic order.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::CobaltAxleMech => Self::OssifiedBruteFlesh,
            Self::OssifiedBruteFlesh => Self::WornRobotArmor,
            Self::WornRobotArmor => Self::OrganicCreatureHide,
            Self::OrganicCreatureHide => Self::TacticalWovenCloth,
            Self::TacticalWovenCloth => Self::CobaltAxleMech,
        }
    }

    /// Construct the production [`MaterialStack`] recipe for this preset.
    pub fn build_stack(self) -> MaterialStack {
        match self {
            Self::CobaltAxleMech => MaterialStack::cobalt_axle_mech(
                LinearRgb::new(0.055, 0.130, 0.300),
                LinearRgb::new(0.76, 0.82, 0.90),
                LinearRgb::new(0.020, 0.022, 0.028),
                LinearRgb::new(0.24, 0.19, 0.12),
                LinearRgb::new(0.28, 0.25, 0.20),
            ),
            Self::OssifiedBruteFlesh => MaterialStack::ossified_brute_flesh(
                LinearRgb::new(0.45, 0.42, 0.39),
                LinearRgb::new(0.036, 0.026, 0.024),
                LinearRgb::new(0.78, 0.74, 0.64),
                LinearRgb::new(0.48, 0.055, 0.048),
            ),
            Self::WornRobotArmor => MaterialStack::worn_robot_armor(
                LinearRgb::new(0.11, 0.24, 0.35),
                LinearRgb::new(0.76, 0.79, 0.84),
                LinearRgb::new(0.38, 0.11, 0.04),
                LinearRgb::new(0.032, 0.030, 0.026),
                LinearRgb::new(0.94, 0.62, 0.08),
            ),
            Self::OrganicCreatureHide => MaterialStack::organic_creature_hide(
                LinearRgb::new(0.10, 0.23, 0.19),
                LinearRgb::new(0.028, 0.036, 0.030),
                LinearRgb::new(0.78, 0.22, 0.10),
                LinearRgb::new(0.50, 0.45, 0.34),
            ),
            Self::TacticalWovenCloth => MaterialStack::tactical_woven_cloth(
                LinearRgb::new(0.15, 0.20, 0.13),
                LinearRgb::new(0.46, 0.43, 0.33),
                LinearRgb::new(0.11, 0.075, 0.042),
            )
            .with_layer(
                MaterialLayer::new(
                    "Upward Crown Dust",
                    LayerSurface::solid(LinearRgb::new(0.46, 0.44, 0.39), 0.96, 0.0)
                        .with_height(0.03),
                    SmartMask::TopDust {
                        normal_threshold: 0.58,
                        sharpness: 3.2,
                        breakup_scale: 8.5,
                        seed: 751,
                    },
                )
                .with_opacity(0.42),
            ),
        }
    }
}

/// Output channel displayed in the live 3D shaderball viewport or 2D tiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PreviewChannel {
    /// Full physically-based GGX Cook-Torrance lit 3D studio shaderball.
    #[default]
    Lit,
    /// Baked PBR base-color albedo map (gamma-corrected sRGB display).
    Albedo,
    /// Baked PBR metallic factor (`0.0` dielectric .. `1.0` bare metal).
    Metallic,
    /// Baked PBR microfacet roughness (`0.04` mirror .. `1.0` matte).
    Roughness,
    /// Mesh geometry curvature mask (`<0.5` concave crease, `>0.5` convex bevel).
    Curvature,
    /// Mesh geometry ambient occlusion visibility (`0.0` occluded .. `1.0` open).
    AmbientOcclusion,
    /// Sobel tangent-space normal map baked from the material height field.
    Normal,
    /// Signed displacement/bump height field remapped to `[0, 1]`.
    Height,
}

impl PreviewChannel {
    /// All eight preview channels in toolbar display order.
    pub const ALL: [Self; 8] = [
        Self::Lit,
        Self::Albedo,
        Self::Metallic,
        Self::Roughness,
        Self::Curvature,
        Self::AmbientOcclusion,
        Self::Normal,
        Self::Height,
    ];

    /// Full descriptive label for inspector readouts and CLI output.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lit => "Lit PBR",
            Self::Albedo => "Albedo",
            Self::Metallic => "Metallic",
            Self::Roughness => "Roughness",
            Self::Curvature => "Curvature",
            Self::AmbientOcclusion => "Ambient Occlusion",
            Self::Normal => "Normal",
            Self::Height => "Height",
        }
    }

    /// Compact pill label fitting inside the studio top toolbar.
    #[inline]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Lit => "LIT",
            Self::Albedo => "ALBEDO",
            Self::Metallic => "METAL",
            Self::Roughness => "ROUGH",
            Self::Curvature => "CURV",
            Self::AmbientOcclusion => "AO",
            Self::Normal => "NORMAL",
            Self::Height => "HEIGHT",
        }
    }

    /// CLI slug for `--channel`.
    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Lit => "lit",
            Self::Albedo => "albedo",
            Self::Metallic => "metallic",
            Self::Roughness => "roughness",
            Self::Curvature => "curvature",
            Self::AmbientOcclusion => "ao",
            Self::Normal => "normal",
            Self::Height => "height",
        }
    }

    /// Parse a CLI or config channel slug case-insensitively.
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "lit" | "pbr" | "shaded" => Some(Self::Lit),
            "albedo" | "basecolor" | "color" => Some(Self::Albedo),
            "metallic" | "metal" => Some(Self::Metallic),
            "roughness" | "rough" => Some(Self::Roughness),
            "curvature" | "curv" => Some(Self::Curvature),
            "ao" | "ambient_occlusion" | "occlusion" => Some(Self::AmbientOcclusion),
            "normal" | "norm" => Some(Self::Normal),
            "height" | "bump" | "disp" => Some(Self::Height),
            _ => None,
        }
    }

    /// Return the next channel in cyclic order (`Tab` shortcut).
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Lit => Self::Albedo,
            Self::Albedo => Self::Metallic,
            Self::Metallic => Self::Roughness,
            Self::Roughness => Self::Curvature,
            Self::Curvature => Self::AmbientOcclusion,
            Self::AmbientOcclusion => Self::Normal,
            Self::Normal => Self::Height,
            Self::Height => Self::Lit,
        }
    }
}

/// CPU-rendered RGBA8 image frame ready for GPU upload via
/// [`rndr_render::load_rgba`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewFrame {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Straight RGBA8 pixel data (`width * height * 4` bytes), top row first.
    pub rgba: Vec<u8>,
}

/// Analytical sculpted bevel/groove metrics evaluated identically in UV space
/// and on the 3D shaderball sphere.
#[derive(Clone, Copy, Debug)]
struct ShaderballSurfaceSample {
    /// Normalized curvature in `[0, 1]` (`0.5` flat, `>0.5` convex, `<0.5` concave).
    curvature: f32,
    /// Ambient occlusion visibility in `[0, 1]`.
    ao: f32,
    /// Local surface thickness in `[0, 1]` (`~0.12` on thin lateral fins).
    thickness: f32,
    /// Sculpted radial profile displacement used to tilt analytical normals.
    relief_slope_u: f32,
    /// Vertical sculpted profile slope used to tilt analytical normals.
    relief_slope_v: f32,
}

/// Evaluate the sculpted **Beveled Shaderball** geometric features from unit
/// sphere coordinates `(sx, sy, sz)` and azimuth `phi = atan2(sx, sz)`.
fn eval_shaderball_features(sx: f32, sy: f32, phi: f32) -> ShaderballSurfaceSample {
    // 1. Chamfered horizontal equatorial & crown bevel ribs around |sy| = 0.34
    //    and |sy| = 0.66, framing the front central decal window (|sy| < 0.22).
    let rib_upper = gaussian(sy - 0.35, 0.048);
    let rib_lower = gaussian(sy + 0.35, 0.048);
    let rib_crown = gaussian(sy - 0.67, 0.042);

    // 2. Vertical armored chamfer ribs framing the front face (|phi| ~ 0.56, 1.18).
    let abs_phi = phi.abs();
    let rib_vert_a = gaussian(abs_phi - 0.56, 0.068) * (1.0 - (sy * sy).min(0.85));
    let rib_vert_b = gaussian(abs_phi - 1.18, 0.075) * (1.0 - (sy * sy).min(0.85));

    // 3. Recessed panel seams / grooves directly flanking the chamfered ribs.
    let groove_eq_u = gaussian(sy - 0.235, 0.036);
    let groove_eq_l = gaussian(sy + 0.235, 0.036);
    let groove_outer_u = gaussian(sy - 0.48, 0.036);
    let groove_outer_l = gaussian(sy + 0.48, 0.036);
    let groove_vert_a = gaussian(abs_phi - 0.69, 0.040) * (1.0 - (sy * sy * 0.85).min(0.85));
    let groove_vert_b = gaussian(abs_phi - 1.30, 0.042) * (1.0 - (sy * sy * 0.85).min(0.85));

    // 4. Combine convex bevel shoulders and concave recessed seams cleanly.
    let concave_pit = groove_eq_u
        .max(groove_eq_l)
        .max(groove_outer_u * 0.94)
        .max(groove_outer_l * 0.94)
        .max(groove_vert_a * 0.96)
        .max(groove_vert_b * 0.90);
    let convex_peak = rib_upper
        .max(rib_lower)
        .max(rib_crown * 0.92)
        .max(rib_vert_a * 0.94)
        .max(rib_vert_b * 0.88)
        * (1.0 - concave_pit * 0.85);

    let curvature = (0.50 + 0.42 * convex_peak - 0.40 * concave_pit).clamp(0.08, 0.95);

    // Deep ambient occlusion inside panel grooves + soft pedestal contact AO at base.
    let base_ao = smoothstep(-0.96, -0.58, sy);
    let groove_ao = 1.0 - 0.84 * concave_pit;
    let ao = (groove_ao * (0.48 + 0.52 * base_ao)).clamp(0.12, 1.0);

    // Thin lateral sculpted fin / ear-lobe zones on left & right crests (|sx| > 0.60, |sy| < 0.38).
    let lateral_mask = smoothstep(0.52, 0.86, sx.abs()) * (1.0 - smoothstep(0.16, 0.48, sy.abs()));
    let thickness = (0.89 - 0.78 * lateral_mask).clamp(0.10, 0.95);

    // Analytical finite slopes along phi (u) and sy (v) for subtle geometric bevel normals.
    let slope_v = (sy - 0.35) * (-rib_upper * 5.0)
        + (sy + 0.35) * (-rib_lower * 5.0)
        + (sy - 0.245) * (groove_eq_u * 10.0)
        + (sy + 0.245) * (groove_eq_l * 10.0)
        + (sy - 0.465) * (groove_outer_u * 8.0)
        + (sy + 0.465) * (groove_outer_l * 8.0);
    let sign_phi = if phi >= 0.0 { 1.0 } else { -1.0 };
    let slope_u = sign_phi
        * ((abs_phi - 0.56) * (-rib_vert_a * 4.5)
            + (abs_phi - 0.67) * (groove_vert_a * 8.5)
            + (abs_phi - 1.18) * (-rib_vert_b * 3.8));

    ShaderballSurfaceSample {
        curvature,
        ao,
        thickness,
        relief_slope_u: slope_u.clamp(-0.65, 0.65),
        relief_slope_v: slope_v.clamp(-0.65, 0.65),
    }
}

/// Generate a rich analytical **Beveled Shaderball** [`GeometryMasks`] grid of
/// `size × size` texels in UV space `[0, 1]^2`.
///
/// The sculpted surface combines convex chamfered ribs (`curvature ~0.88`),
/// recessed panel seams and grooves (`curvature ~0.14`, `ao ~0.16`), an upward
/// dome crown (`world_normal.y > 0.7`), thin lateral fin lobes
/// (`thickness ~0.12` vs core `~0.89`), and continuous 3D sphere coordinates so
/// every [`SmartMask`] generator reacts distinctly.
pub fn generate_shaderball_masks(size: u32) -> GeometryMasks {
    let dim = size.max(4);
    let w = dim as usize;
    let total = w * w;
    let inv = 1.0 / dim as f32;

    let mut curvature = Vec::with_capacity(total);
    let mut ambient_occlusion = Vec::with_capacity(total);
    let mut world_position = Vec::with_capacity(total);
    let mut world_normal = Vec::with_capacity(total);
    let mut thickness = Vec::with_capacity(total);

    for y in 0..w {
        let v = (y as f32 + 0.5) * inv;
        let theta = v * PI;
        let sin_t = theta.sin();
        let cos_t = theta.cos(); // +1 at top (v=0), 0 at equator (v=0.5), -1 at bottom (v=1).

        for x in 0..w {
            let u = (x as f32 + 0.5) * inv;
            let phi = (u - 0.5) * 2.0 * PI;
            let sin_p = phi.sin();
            let cos_p = phi.cos();

            // Unit sphere surface point: +Y up, +Z front toward viewer (u=0.5, v=0.5).
            let sx = sin_t * sin_p;
            let sy = cos_t;
            let sz = sin_t * cos_p;

            let sample = eval_shaderball_features(sx, sy, phi);

            // Tangent basis on the unit sphere to tilt geometric normal across bevels.
            let t_u = Vec3::new(cos_p, 0.0, -sin_p);
            let t_v = Vec3::new(cos_t * sin_p, -sin_t, cos_t * cos_p);
            let base_n = Vec3::new(sx, sy, sz);
            let sculpted_n = (base_n + t_u * (sample.relief_slope_u * 0.28)
                - t_v * (sample.relief_slope_v * 0.28))
                .normalize_or_zero();
            let final_n = if sculpted_n.length_squared() > 1e-6 {
                sculpted_n
            } else {
                Vec3::Y
            };

            curvature.push(sample.curvature);
            ambient_occlusion.push(sample.ao);
            world_position.push([sx, sy, sz]);
            world_normal.push([final_n.x, final_n.y, final_n.z]);
            thickness.push(sample.thickness);
        }
    }

    GeometryMasks {
        width: dim,
        height: dim,
        curvature,
        ambient_occlusion,
        world_position,
        world_normal,
        thickness,
        cavity: Vec::new(),
    }
}

/// Render an anti-aliased 3D **Studio PBR Shaderball** preview frame of
/// `size × size` RGBA8 pixels using real GGX Cook-Torrance specular,
/// Fresnel-Schlick, procedural studio IBL softbox reflections, 3-point
/// key/fill/rim lighting, height-derived normal perturbation, and ACES filmic
/// tone mapping.
///
/// For non-[`PreviewChannel::Lit`] channels, the selected channel map is mapped
/// cleanly onto the 3D shaderball sphere so geometry masks and baked PBR maps
/// can be inspected in spatial context.
pub fn render_shaderball_preview(
    pbr: &BakedPbrMaps,
    masks: &GeometryMasks,
    channel: PreviewChannel,
    size: u32,
    light_yaw_deg: f32,
) -> PreviewFrame {
    let dim = size.max(16);
    let w = dim as usize;
    let total = w * w;
    let mut rgba = vec![0u8; total * 4];

    let normal_map = if matches!(channel, PreviewChannel::Lit | PreviewChannel::Normal) {
        Some(pbr.bake_normal_map())
    } else {
        None
    };

    let yaw = light_yaw_deg.to_radians();
    let key_dir = Vec3::new(yaw.sin() * 0.78, 0.62, yaw.cos() * 0.78).normalize();
    let fill_dir =
        Vec3::new((yaw + 2.25).sin() * 0.90, 0.26, (yaw + 2.25).cos() * 0.90).normalize();
    let rim_dir = Vec3::new((yaw - 2.65).sin() * 0.82, 0.54, (yaw - 2.65).cos() * 0.82).normalize();

    let ctx = ShaderballRenderCtx {
        pbr,
        masks,
        normal_map: normal_map.as_deref(),
        channel,
        key_dir,
        fill_dir,
        rim_dir,
    };

    let inv_dim = 1.0 / dim as f32;
    let center_x = 0.0f32;
    let center_y = -0.045f32;
    let outer_r = 0.79f32;
    let aa_band = 3.2 * inv_dim;

    let (pixels, _) = rgba.as_chunks_mut::<4>();

    for y in 0..w {
        for x in 0..w {
            let nx_c = ((x as f32 + 0.5) * inv_dim) * 2.0 - 1.0;
            let ny_c = ((y as f32 + 0.5) * inv_dim) * 2.0 - 1.0;

            let dx = (nx_c - center_x) / outer_r;
            let dy = -(ny_c - center_y) / outer_r;
            let dist = (dx * dx + dy * dy).sqrt();

            // 2x2 supersampling along silhouette and aperture boundaries for crisp AA.
            let near_edge = (dist - 1.0).abs() < aa_band * 2.5
                || (channel == PreviewChannel::Lit && dist < 1.0 && is_near_aperture(dx, dy));

            let srgb = if near_edge {
                let offsets = [
                    (-0.25f32, -0.25f32),
                    (0.25, -0.25),
                    (-0.25, 0.25),
                    (0.25, 0.25),
                ];
                let mut acc = Vec3::ZERO;
                for (ox, oy) in offsets {
                    let sx = ((x as f32 + 0.5 + ox) * inv_dim) * 2.0 - 1.0;
                    let sy = ((y as f32 + 0.5 + oy) * inv_dim) * 2.0 - 1.0;
                    acc += eval_shaderball_pixel(&ctx, sx, sy, center_x, center_y, outer_r);
                }
                acc * 0.25
            } else {
                eval_shaderball_pixel(&ctx, nx_c, ny_c, center_x, center_y, outer_r)
            };

            pixels[y * w + x] = [encode_u8(srgb.x), encode_u8(srgb.y), encode_u8(srgb.z), 255];
        }
    }

    PreviewFrame {
        width: dim,
        height: dim,
        rgba,
    }
}

/// Render a flat 2D square UV channel map (`size × size` RGBA8) for the
/// studio's 4-tile PBR & geometry breakdown strip.
pub fn render_channel_thumbnail(
    pbr: &BakedPbrMaps,
    masks: &GeometryMasks,
    channel: PreviewChannel,
    size: u32,
) -> PreviewFrame {
    let dim = size.max(8);
    let w = dim as usize;
    let mut rgba = vec![0u8; w * w * 4];
    let normal_map = if channel == PreviewChannel::Normal {
        Some(pbr.bake_normal_map())
    } else {
        None
    };

    let inv = 1.0 / dim as f32;
    let (pixels, _) = rgba.as_chunks_mut::<4>();

    for y in 0..w {
        let v = (y as f32 + 0.5) * inv;
        for x in 0..w {
            let u = (x as f32 + 0.5) * inv;
            let srgb = sample_channel_srgb(pbr, masks, normal_map.as_deref(), channel, u, v);
            pixels[y * w + x] = [encode_u8(srgb.x), encode_u8(srgb.y), encode_u8(srgb.z), 255];
        }
    }

    PreviewFrame {
        width: dim,
        height: dim,
        rgba,
    }
}

struct ShaderballRenderCtx<'a> {
    pbr: &'a BakedPbrMaps,
    masks: &'a GeometryMasks,
    normal_map: Option<&'a [u8]>,
    channel: PreviewChannel,
    key_dir: Vec3,
    fill_dir: Vec3,
    rim_dir: Vec3,
}

const APERTURE_DIR: Vec3 = Vec3::new(0.556, -0.434, 0.708);
const APERTURE_COS_OUTER: f32 = 0.946;
const APERTURE_COS_INNER: f32 = 0.958;

#[inline]
fn is_near_aperture(dx: f32, dy: f32) -> bool {
    let r2 = dx * dx + dy * dy;
    if r2 >= 1.0 {
        return false;
    }
    let dz = (1.0 - r2).sqrt();
    let d = Vec3::new(dx, dy, dz).dot(APERTURE_DIR);
    d > APERTURE_COS_OUTER - 0.045
}

fn eval_shaderball_pixel(
    ctx: &ShaderballRenderCtx<'_>,
    sx: f32,
    sy: f32,
    center_x: f32,
    center_y: f32,
    outer_r: f32,
) -> Vec3 {
    let bg = studio_backdrop_srgb(sx, sy, center_x, center_y, outer_r);
    let lx = (sx - center_x) / outer_r;
    let ly = -(sy - center_y) / outer_r;
    let r2 = lx * lx + ly * ly;
    if r2 > 1.0 {
        return bg;
    }

    let lz = (1.0 - r2).sqrt();
    let sphere_p = Vec3::new(lx, ly, lz);

    if ctx.channel == PreviewChannel::Lit {
        let ap_dot = sphere_p.dot(APERTURE_DIR);
        if ap_dot > APERTURE_COS_INNER {
            return shade_inner_core(ctx, lx, ly);
        }
    }

    let phi = lx.atan2(lz);
    let theta = ly.clamp(-1.0, 1.0).acos();
    let u = (phi / (2.0 * PI) + 0.5).clamp(0.0, 1.0);
    let v = (theta / PI).clamp(0.0, 1.0);

    if ctx.channel != PreviewChannel::Lit {
        let raw = sample_channel_srgb(ctx.pbr, ctx.masks, ctx.normal_map, ctx.channel, u, v);
        let shade = 0.72 + 0.28 * lz.powf(0.45);
        return (raw * shade).clamp(Vec3::ZERO, Vec3::ONE);
    }

    let albedo = sample_albedo_linear(ctx.pbr, u, v);
    let (roughness, metallic) = sample_mr(ctx.pbr, u, v);
    let surface = ctx.masks.sample(u, v);
    let feat = eval_shaderball_features(lx, ly, phi);

    let n_geom = Vec3::from_array(surface.world_normal).normalize_or_zero();
    let n_base = if n_geom.length_squared() > 1e-6 {
        n_geom
    } else {
        sphere_p
    };
    let tangent = Vec3::new(phi.cos(), 0.0, -phi.sin()).normalize_or_zero();
    let bitangent = n_base.cross(tangent).normalize_or_zero();

    let mut n = if let Some(nmap) = ctx.normal_map {
        let tn = sample_normal_tangent(nmap, ctx.pbr.width, ctx.pbr.height, u, v);
        (tangent * tn.x + bitangent * tn.y + n_base * tn.z).normalize_or_zero()
    } else {
        n_base
    };

    let ap_dot = sphere_p.dot(APERTURE_DIR);
    if ap_dot > APERTURE_COS_OUTER {
        let lip_t = ((ap_dot - APERTURE_COS_OUTER) / (APERTURE_COS_INNER - APERTURE_COS_OUTER))
            .clamp(0.0, 1.0);
        let inward = (APERTURE_DIR - sphere_p * ap_dot).normalize_or_zero();
        n = (n + inward * (lip_t * 0.72)).normalize_or_zero();
    }
    if n.length_squared() < 1e-6 {
        n = sphere_p;
    }

    let view_dir = Vec3::Z;
    let linear_lit = shade_pbr_point(
        ctx,
        n,
        view_dir,
        albedo,
        roughness,
        metallic,
        surface.ambient_occlusion * (0.90 + 0.10 * feat.ao),
        surface.thickness,
    );

    aces_to_srgb(linear_lit)
}

fn shade_inner_core(ctx: &ShaderballRenderCtx<'_>, lx: f32, ly: f32) -> Vec3 {
    let core_r = 0.78f32;
    let cx = lx / core_r;
    let cy = ly / core_r;
    let r2 = cx * cx + cy * cy;
    if r2 >= 1.0 {
        return Vec3::new(0.04, 0.05, 0.07);
    }
    let cz = (1.0 - r2).sqrt();
    let n = Vec3::new(cx, cy, cz).normalize();
    let core_albedo = Vec3::new(0.24, 0.28, 0.36);
    let lit = shade_pbr_point(ctx, n, Vec3::Z, core_albedo, 0.20, 0.92, 0.74, 1.0);
    aces_to_srgb(lit)
}

#[allow(clippy::too_many_arguments)]
fn shade_pbr_point(
    ctx: &ShaderballRenderCtx<'_>,
    n: Vec3,
    v: Vec3,
    albedo: Vec3,
    roughness: f32,
    metallic: f32,
    ao: f32,
    thickness: f32,
) -> Vec3 {
    let rough = roughness.clamp(0.04, 1.0);
    let metal = metallic.clamp(0.0, 1.0);
    let f0 = Vec3::splat(0.04).lerp(albedo, metal);
    let ndotv = n.dot(v).max(1e-4);

    let mut lo = Vec3::ZERO;

    let lights = [
        (ctx.key_dir, Vec3::new(3.35, 3.18, 2.95)),
        (ctx.fill_dir, Vec3::new(0.76, 0.96, 1.28)),
        (ctx.rim_dir, Vec3::new(1.75, 2.10, 2.45)),
    ];

    for (l_dir, radiance) in lights {
        let ndotl = n.dot(l_dir).max(0.0);
        if ndotl > 0.0 {
            let h = (v + l_dir).normalize();
            let ndoth = n.dot(h).max(0.0);
            let hdotv = h.dot(v).max(0.0);

            let d = distribution_ggx(ndoth, rough);
            let g = geometry_smith(ndotv, ndotl, rough);
            let f = fresnel_schlick(hdotv, f0);

            let spec = (d * g * f) / (4.0 * ndotv * ndotl + 1e-4);
            let kd = (Vec3::ONE - f) * (1.0 - metal);
            let diffuse = kd * albedo / PI;

            lo += (diffuse + spec) * radiance * ndotl;
        }

        if metal < 0.2 && thickness < 0.55 {
            let thin = ((0.55 - thickness) / 0.55).clamp(0.0, 1.0);
            let wrap = (n.dot(l_dir) + 0.45).clamp(0.0, 1.0) * 0.42;
            let back = ((-l_dir).dot(v).max(0.0) + 0.25).clamp(0.0, 1.0);
            let sss = albedo * Vec3::new(1.35, 0.58, 0.34) * thin * (wrap + back * 0.35) * 0.30;
            lo += sss * radiance * (1.0 - metal);
        }
    }

    let refl = reflect(-v, n);
    let env_spec = sample_studio_env(refl, rough);
    let env_diff = sample_studio_env(n, 0.95);
    let f_env = fresnel_schlick_roughness(ndotv, f0, rough);
    let kd_env = (Vec3::ONE - f_env) * (1.0 - metal);
    let ambient =
        (kd_env * albedo * env_diff * 0.65 + f_env * env_spec * (1.0 - rough * 0.52)) * ao;

    lo + ambient
}

fn sample_studio_env(dir: Vec3, roughness: f32) -> Vec3 {
    let y = dir.y.clamp(-1.0, 1.0);
    let floor = Vec3::new(0.05, 0.06, 0.08);
    let horizon = Vec3::new(0.18, 0.23, 0.31);
    let sky = Vec3::new(0.42, 0.50, 0.64);
    let mut env = if y >= 0.0 {
        horizon.lerp(sky, y.powf(0.65))
    } else {
        horizon.lerp(floor, (-y).powf(0.55))
    };

    let exp = (1.0 / (roughness * roughness + 0.04)).clamp(2.0, 48.0);
    let box_top = dir.dot(Vec3::new(-0.22, 0.94, 0.25).normalize()).max(0.0);
    let box_side = dir.dot(Vec3::new(0.84, 0.36, 0.40).normalize()).max(0.0);
    let box_rim = dir.dot(Vec3::new(-0.78, 0.44, -0.44).normalize()).max(0.0);

    env +=
        Vec3::new(1.55, 1.50, 1.44) * box_top.powf(exp * 0.55) * (0.45 + 0.55 * (1.0 - roughness));
    env +=
        Vec3::new(0.88, 1.05, 1.32) * box_side.powf(exp * 0.70) * (0.35 + 0.65 * (1.0 - roughness));
    env += Vec3::new(0.65, 0.92, 1.18) * box_rim.powf(exp * 0.60) * 0.45;
    env
}

fn studio_backdrop_srgb(sx: f32, sy: f32, cx: f32, cy: f32, outer_r: f32) -> Vec3 {
    let rx = sx - cx;
    let ry = sy - (cy - 0.12);
    let radial = (rx * rx + ry * ry).sqrt().clamp(0.0, 1.5);
    let t = (radial / 1.35).clamp(0.0, 1.0);
    let center_col = Vec3::new(0.088, 0.106, 0.145);
    let edge_col = Vec3::new(0.024, 0.029, 0.042);
    let mut bg = center_col.lerp(edge_col, t * t * (3.0 - 2.0 * t));

    let sh_x = (sx - cx) / (outer_r * 0.88);
    let sh_y = (sy - (cy + outer_r * 0.97)) / (outer_r * 0.17);
    let sh_d2 = sh_x * sh_x + sh_y * sh_y;
    if sh_d2 < 2.2 {
        let shadow = (-sh_d2 * 1.9).exp();
        bg *= 1.0 - 0.72 * shadow;
    }
    bg
}

fn sample_channel_srgb(
    pbr: &BakedPbrMaps,
    masks: &GeometryMasks,
    normal_map: Option<&[u8]>,
    channel: PreviewChannel,
    u: f32,
    v: f32,
) -> Vec3 {
    match channel {
        PreviewChannel::Lit | PreviewChannel::Albedo => {
            let lin = sample_albedo_linear(pbr, u, v);
            linear_to_srgb_vec(lin)
        }
        PreviewChannel::Metallic => {
            let (_, metal) = sample_mr(pbr, u, v);
            Vec3::splat(metal)
        }
        PreviewChannel::Roughness => {
            let (rough, _) = sample_mr(pbr, u, v);
            Vec3::splat(rough)
        }
        PreviewChannel::Curvature => {
            let curv = masks.sample(u, v).curvature;
            if curv < 0.5 {
                let t = (curv * 2.0).clamp(0.0, 1.0);
                Vec3::new(0.10, 0.34, 0.72).lerp(Vec3::new(0.36, 0.40, 0.48), t)
            } else {
                let t = ((curv - 0.5) * 2.0).clamp(0.0, 1.0);
                Vec3::new(0.36, 0.40, 0.48).lerp(Vec3::new(0.98, 0.80, 0.36), t)
            }
        }
        PreviewChannel::AmbientOcclusion => {
            let ao = masks.sample(u, v).ambient_occlusion;
            Vec3::splat(ao)
        }
        PreviewChannel::Normal => {
            if let Some(nmap) = normal_map {
                let tn = sample_normal_tangent(nmap, pbr.width, pbr.height, u, v);
                Vec3::new(tn.x * 0.5 + 0.5, tn.y * 0.5 + 0.5, tn.z * 0.5 + 0.5)
                    .clamp(Vec3::ZERO, Vec3::ONE)
            } else {
                Vec3::new(0.5, 0.5, 1.0)
            }
        }
        PreviewChannel::Height => {
            let h = sample_height(pbr, u, v);
            Vec3::splat((h * 0.5 + 0.5).clamp(0.0, 1.0))
        }
    }
}

fn sample_albedo_linear(pbr: &BakedPbrMaps, u: f32, v: f32) -> Vec3 {
    sample_rgba8_bilinear(&pbr.albedo_rgba8, pbr.width, pbr.height, u, v)
}

fn sample_mr(pbr: &BakedPbrMaps, u: f32, v: f32) -> (f32, f32) {
    let rgb = sample_rgba8_bilinear(&pbr.metallic_roughness_rgba8, pbr.width, pbr.height, u, v);
    (rgb.y.clamp(0.04, 1.0), rgb.z.clamp(0.0, 1.0))
}

fn sample_normal_tangent(nmap: &[u8], width: u32, height: u32, u: f32, v: f32) -> Vec3 {
    let enc = sample_rgba8_bilinear(nmap, width, height, u, v);
    Vec3::new(enc.x * 2.0 - 1.0, enc.y * 2.0 - 1.0, enc.z * 2.0 - 1.0).normalize_or_zero()
}

fn sample_rgba8_bilinear(buf: &[u8], width: u32, height: u32, u: f32, v: f32) -> Vec3 {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || buf.len() < w * h * 4 {
        return Vec3::splat(0.5);
    }
    let fx = (u.clamp(0.0, 1.0) * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (v.clamp(0.0, 1.0) * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;

    let fetch = |x: usize, y: usize| -> Vec3 {
        let i = (y * w + x) * 4;
        Vec3::new(
            buf[i] as f32 / 255.0,
            buf[i + 1] as f32 / 255.0,
            buf[i + 2] as f32 / 255.0,
        )
    };

    let c00 = fetch(x0, y0);
    let c10 = fetch(x1, y0);
    let c01 = fetch(x0, y1);
    let c11 = fetch(x1, y1);
    let top = c00.lerp(c10, tx);
    let bot = c01.lerp(c11, tx);
    top.lerp(bot, ty)
}

fn sample_height(pbr: &BakedPbrMaps, u: f32, v: f32) -> f32 {
    let w = pbr.width as usize;
    let h = pbr.height as usize;
    if w == 0 || h == 0 || pbr.height_field.len() < w * h {
        return 0.0;
    }
    let fx = (u.clamp(0.0, 1.0) * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (v.clamp(0.0, 1.0) * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;

    let h00 = pbr.height_field[y0 * w + x0];
    let h10 = pbr.height_field[y0 * w + x1];
    let h01 = pbr.height_field[y1 * w + x0];
    let h11 = pbr.height_field[y1 * w + x1];
    let top = h00 + (h10 - h00) * tx;
    let bot = h01 + (h11 - h01) * tx;
    top + (bot - top) * ty
}

#[inline]
fn distribution_ggx(ndoth: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let denom = ndoth * ndoth * (a2 - 1.0) + 1.0;
    a2 / (PI * denom * denom + 1e-6)
}

#[inline]
fn geometry_schlick_ggx(ndotv: f32, roughness: f32) -> f32 {
    let r = roughness + 1.0;
    let k = (r * r) / 8.0;
    ndotv / (ndotv * (1.0 - k) + k)
}

#[inline]
fn geometry_smith(ndotv: f32, ndotl: f32, roughness: f32) -> f32 {
    geometry_schlick_ggx(ndotv, roughness) * geometry_schlick_ggx(ndotl, roughness)
}

#[inline]
fn fresnel_schlick(cos_theta: f32, f0: Vec3) -> Vec3 {
    let m = (1.0 - cos_theta).clamp(0.0, 1.0);
    let m5 = m * m * m * m * m;
    f0 + (Vec3::ONE - f0) * m5
}

#[inline]
fn fresnel_schlick_roughness(cos_theta: f32, f0: Vec3, roughness: f32) -> Vec3 {
    let m = (1.0 - cos_theta).clamp(0.0, 1.0);
    let m5 = m * m * m * m * m;
    let max_f = Vec3::splat(1.0 - roughness).max(f0);
    f0 + (max_f - f0) * m5
}

#[inline]
fn reflect(i: Vec3, n: Vec3) -> Vec3 {
    i - n * (2.0 * i.dot(n))
}

#[inline]
fn aces_to_srgb(linear: Vec3) -> Vec3 {
    let mapped = Vec3::new(
        aces_channel(linear.x),
        aces_channel(linear.y),
        aces_channel(linear.z),
    );
    linear_to_srgb_vec(mapped)
}

#[inline]
fn aces_channel(x: f32) -> f32 {
    let v = x.max(0.0);
    ((v * (2.51 * v + 0.03)) / (v * (2.43 * v + 0.59) + 0.14)).clamp(0.0, 1.0)
}

#[inline]
fn linear_to_srgb_vec(c: Vec3) -> Vec3 {
    Vec3::new(
        linear_to_srgb(c.x),
        linear_to_srgb(c.y),
        linear_to_srgb(c.z),
    )
}

#[inline]
fn linear_to_srgb(c: f32) -> f32 {
    let clamped = c.clamp(0.0, 1.0);
    if clamped <= 0.003_130_8 {
        clamped * 12.92
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    }
}

#[inline]
fn encode_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn gaussian(x: f32, sigma: f32) -> f32 {
    let t = x / sigma;
    (-0.5 * t * t).exp()
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// =============================================================================
// LIVE 3D FINISH REVIEW MESH, BAKED GEOMETRY MASKS & HOT-SWAP GLB BUILDER
// =============================================================================

/// 3D hero review mesh displayed in the live Vulkan [`rndr_motion::Viewport`]
/// during Finish Review mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReviewMeshKind {
    /// Faceted beveled `AXLE_07` torso, angled shoulder armor, waist swivel,
    /// and articulated sensor head turret assembly.
    AxleMech,
    /// Sculpted dark-fantasy ossified brute bust with protruding ribcage crests,
    /// heavy deltoids, and horned brow skull.
    OssifiedBrute,
}

impl ReviewMeshKind {
    /// Scene outliner root collection name for this 3D hero asset.
    #[inline]
    pub const fn collection_name(self) -> &'static str {
        match self {
            Self::AxleMech => "AXLE_07",
            Self::OssifiedBrute => "OSSIFIED_BRUTE",
        }
    }

    /// Outliner scene-object hierarchy labels paired with this 3D review asset.
    pub const fn outliner_items(self) -> &'static [(&'static str, bool)] {
        match self {
            Self::AxleMech => &[
                ("Cobalt Bodywork", false),
                ("Sensor Head", true),
                ("Waist Swivel", false),
                ("Drive Wheels", false),
                ("Shoulder Pivots", false),
                ("Arm Grippers", false),
                ("Key Light", false),
                ("Orbit Camera", false),
            ],
            Self::OssifiedBrute => &[
                ("Ossified Flesh Core", true),
                ("Ribcage Crests", false),
                ("Horned Skull", false),
                ("Deltoid Shoulders", false),
                ("Key Light", false),
                ("Orbit Camera", false),
            ],
        }
    }

    /// Active focal part label displayed in the 3D viewport HUD bar.
    #[inline]
    pub const fn hud_part_label(self) -> &'static str {
        match self {
            Self::AxleMech => "AXLE_07 | Sensor Head",
            Self::OssifiedBrute => "OSSIFIED_BRUTE | Ribcage Bust",
        }
    }
}

/// Cached UV-unwrapped 3D review mesh and its pre-baked high-to-low
/// [`GeometryMasks`], enabling fast patina/layer rebaking without re-running
/// BVH ray-casting on every material tweak.
#[derive(Clone, Debug)]
pub struct CachedReviewMesh {
    /// Which 3D archetype this cached geometry represents.
    pub kind: ReviewMeshKind,
    /// UV-unwrapped indexed triangle mesh ready for glTF packaging.
    pub unwrapped_mesh: BakeTriMesh,
    /// High-to-low ray-baked curvature, AO, tangent normal, and thickness maps.
    pub baked_maps: BakedMeshMaps,
    /// [`GeometryMasks`] projection fed directly into [`MaterialStack::bake`].
    pub geometry_masks: GeometryMasks,
    /// Square texture resolution used when baking this mesh.
    pub bake_size: u32,
}

/// Build, UV-unwrap, and BVH-ray-bake a 3D Finish Review hero mesh (`AxleMech`
/// or `OssifiedBrute`) at `bake_size × bake_size`.
pub fn build_review_mesh(kind: ReviewMeshKind, bake_size: u32) -> Result<CachedReviewMesh, String> {
    let dim = bake_size.max(32);
    let high_mesh = match kind {
        ReviewMeshKind::AxleMech => build_axle_mech_mesh()?,
        ReviewMeshKind::OssifiedBrute => build_ossified_brute_bust_mesh()?,
    };

    let unwrapped = unwrap_and_pack_uvs(
        &high_mesh,
        &[],
        &UvUnwrapConfig {
            angle_threshold_deg: match kind {
                ReviewMeshKind::AxleMech => 42.0,
                ReviewMeshKind::OssifiedBrute => 52.0,
            },
            gutter_px: 3,
            atlas_size: dim,
            split_by_material: true,
        },
    )?;

    let baked_maps = bake_high_to_low(
        &high_mesh,
        &unwrapped.mesh,
        &BakeConfig {
            width: dim,
            height: dim,
            cage_offset: 0.03,
            max_ray_distance: 0.20,
            ao_samples: 8,
            ao_max_distance: 0.65,
            thickness_samples: 4,
            thickness_max_distance: 0.75,
            dilation_px: 3,
        },
    )?;

    let geometry_masks = baked_maps.to_geometry_masks();
    Ok(CachedReviewMesh {
        kind,
        unwrapped_mesh: unwrapped.mesh,
        baked_maps,
        geometry_masks,
        bake_size: dim,
    })
}

fn bevel_convex_edges(
    mesh: &mut HalfEdgeMesh,
    width: f32,
    min_dihedral_deg: f32,
) -> Result<(), String> {
    let face_normals: Vec<Vec3> = (0..mesh.face_count())
        .map(|fi| mesh.face_normal(FaceId(fi as u32)))
        .collect();
    let face_centers: Vec<Vec3> = (0..mesh.face_count())
        .map(|fi| mesh.face_center(FaceId(fi as u32)))
        .collect();

    let mut convex_edges = Vec::new();
    for ei in 0..mesh.edge_count() {
        let eid = EdgeId(ei as u32);
        let ef = mesh.edge_faces(eid);
        if ef.len() != 2 {
            continue;
        }
        let f0 = ef[0].0 as usize;
        let f1 = ef[1].0 as usize;
        let n0 = face_normals[f0];
        let n1 = face_normals[f1];
        let dihedral = n0.dot(n1).clamp(-1.0, 1.0).acos().to_degrees();
        let is_convex = (n1 - n0).dot(face_centers[f1] - face_centers[f0]) > 1e-4;
        if is_convex && dihedral >= min_dihedral_deg {
            convex_edges.push(eid);
        }
    }

    if !convex_edges.is_empty() {
        for &eid in &convex_edges {
            mesh.set_bevel_weight(eid, 1.0)?;
        }
        mesh.bevel_edges(&convex_edges, width)?;
    }
    Ok(())
}

fn set_all_face_material(mesh: &mut HalfEdgeMesh, material_slot: u32) {
    for face in mesh.faces_mut() {
        face.material_slot = material_slot;
    }
}

fn make_beveled_armor_box(
    half_extents: Vec3,
    bevel: f32,
    mat_slot: u32,
) -> Result<HalfEdgeMesh, String> {
    let mut m = HalfEdgeMesh::box_mesh(half_extents);
    bevel_convex_edges(&mut m, bevel, 25.0)?;

    // Add a coplanar inset support loop onto every large planar armor face so its
    // interior vertices hold neutral 0.50 curvature while beveled chamfer edges
    // retain high convex curvature (> 0.80) for localized metallic edge wear.
    let face_count = m.face_count();
    let mut large_faces = Vec::new();
    for fi in 0..face_count {
        let fid = FaceId(fi as u32);
        let verts = m.face_vertices(fid);
        if verts.len() != 4 {
            continue;
        }
        let mut min_edge = f32::INFINITY;
        for w in 0..4 {
            let a = m.vertices()[verts[w].0 as usize].position;
            let b = m.vertices()[verts[(w + 1) % 4].0 as usize].position;
            min_edge = min_edge.min(a.distance(b));
        }
        if min_edge > bevel * 2.4 {
            large_faces.push(fid);
        }
    }
    for fid in large_faces {
        let _ = m.inset_faces(&[fid], bevel * 0.55, 0.0);
    }

    set_all_face_material(&mut m, mat_slot);
    Ok(m)
}

fn make_beveled_cylinder(
    extent: f32,
    height: f32,
    segments: u32,
    bevel: f32,
    mat_slot: u32,
) -> Result<HalfEdgeMesh, String> {
    let mut m = HalfEdgeMesh::cylinder_mesh(extent, height, segments);
    bevel_convex_edges(&mut m, bevel, 35.0)?;
    set_all_face_material(&mut m, mat_slot);
    Ok(m)
}

/// Construct the faceted beveled `AXLE_07` torso + sensor head + angled
/// shoulder armor kitbash assembly (material slot 0 = baked bodywork PBR,
/// slot 1 = dark graphite mechanical joints/optics, slot 2 = cyan sensor optic).
fn build_axle_mech_mesh() -> Result<BakeTriMesh, String> {
    let mut asm = KitbashAssembly::new();

    // 1. Main faceted torso core block + forward sloped sternum wedge.
    let torso_core = make_beveled_armor_box(Vec3::new(0.32, 0.30, 0.24), 0.042, 0)?;
    let chest_plate = make_beveled_armor_box(Vec3::new(0.28, 0.24, 0.14), 0.036, 0)?;
    // 2. Iconic dramatic faceted shoulder pauldron shields (angled like AXLE_07).
    let shoulder_shield = make_beveled_armor_box(Vec3::new(0.18, 0.31, 0.28), 0.044, 0)?;
    let shoulder_cap = make_beveled_armor_box(Vec3::new(0.15, 0.11, 0.22), 0.028, 0)?;
    // 3. Elevated Sensor Head armored optical block + side coaxial scope barrel.
    let sensor_housing = make_beveled_armor_box(Vec3::new(0.14, 0.14, 0.34), 0.028, 0)?;
    let sensor_hood = make_beveled_armor_box(Vec3::new(0.12, 0.06, 0.18), 0.016, 1)?;
    let scope_tube = make_beveled_cylinder(0.052, 0.36, 10, 0.010, 1)?;
    let optic_lens = make_beveled_cylinder(0.044, 0.05, 10, 0.006, 2)?;
    // 4. Waist swivel mechanical drum, hip armor, shoulder pivot hubs & arm struts.
    let waist_hub = make_beveled_cylinder(0.20, 0.18, 12, 0.018, 1)?;
    let hip_chassis = make_beveled_armor_box(Vec3::new(0.34, 0.14, 0.24), 0.032, 0)?;
    let pivot_drum = make_beveled_cylinder(0.12, 0.16, 10, 0.015, 1)?;
    let arm_strut = make_beveled_armor_box(Vec3::new(0.10, 0.28, 0.12), 0.022, 0)?;
    let neck_collar = make_beveled_cylinder(0.13, 0.15, 10, 0.014, 1)?;

    for (name, mesh) in [
        ("torso_core", torso_core),
        ("chest_plate", chest_plate),
        ("shoulder_shield", shoulder_shield),
        ("shoulder_cap", shoulder_cap),
        ("sensor_housing", sensor_housing),
        ("sensor_hood", sensor_hood),
        ("scope_tube", scope_tube),
        ("optic_lens", optic_lens),
        ("waist_hub", waist_hub),
        ("hip_chassis", hip_chassis),
        ("pivot_drum", pivot_drum),
        ("arm_strut", arm_strut),
        ("neck_collar", neck_collar),
    ] {
        asm.add_part(KitbashPart {
            name: name.to_string(),
            pivot: Vec3::ZERO,
            mesh,
        });
    }

    let hip_id = asm.add_node(AssemblyNode {
        name: "HipChassis".to_string(),
        part_name: "hip_chassis".to_string(),
        parent: None,
        translation: Vec3::new(0.0, 0.16, 0.0),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    let waist_id = asm.add_node(AssemblyNode {
        name: "WaistSwivel".to_string(),
        part_name: "waist_hub".to_string(),
        parent: Some(hip_id),
        translation: Vec3::new(0.0, 0.18, 0.0),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    let torso_id = asm.add_node(AssemblyNode {
        name: "TorsoCore".to_string(),
        part_name: "torso_core".to_string(),
        parent: Some(waist_id),
        translation: Vec3::new(0.0, 0.30, 0.02),
        rotation: Quat::from_rotation_x(0.06),
        scale: Vec3::ONE,
    })?;
    asm.add_node(AssemblyNode {
        name: "ChestPlate".to_string(),
        part_name: "chest_plate".to_string(),
        parent: Some(torso_id),
        translation: Vec3::new(0.0, 0.02, 0.18),
        rotation: Quat::from_rotation_x(-0.18),
        scale: Vec3::ONE,
    })?;

    // Dramatic angled faceted left & right shoulder pauldrons + pivot hubs + arm struts.
    for side in [-1.0_f32, 1.0_f32] {
        let piv = asm.add_node(AssemblyNode {
            name: format!("ShoulderPivot_{side:+.0}"),
            part_name: "pivot_drum".to_string(),
            parent: Some(torso_id),
            translation: Vec3::new(0.42 * side, 0.12, -0.02),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            scale: Vec3::ONE,
        })?;
        let sh = asm.add_node(AssemblyNode {
            name: format!("ShoulderShield_{side:+.0}"),
            part_name: "shoulder_shield".to_string(),
            parent: Some(torso_id),
            translation: Vec3::new(0.54 * side, 0.14, 0.05),
            rotation: Quat::from_rotation_y(-0.26 * side) * Quat::from_rotation_z(-0.34 * side),
            scale: Vec3::ONE,
        })?;
        asm.add_node(AssemblyNode {
            name: format!("ShoulderCap_{side:+.0}"),
            part_name: "shoulder_cap".to_string(),
            parent: Some(sh),
            translation: Vec3::new(0.04 * side, 0.25, -0.04),
            rotation: Quat::from_rotation_z(0.24 * side),
            scale: Vec3::ONE,
        })?;
        asm.add_node(AssemblyNode {
            name: format!("ArmStrut_{side:+.0}"),
            part_name: "arm_strut".to_string(),
            parent: Some(piv),
            translation: Vec3::new(-0.22, -0.14 * side, 0.06),
            rotation: Quat::from_rotation_x(0.32),
            scale: Vec3::ONE,
        })?;
    }

    // Articulated neck + long cantilevered Sensor Head housing + coaxial scope + glowing lens.
    let neck_id = asm.add_node(AssemblyNode {
        name: "NeckCollar".to_string(),
        part_name: "neck_collar".to_string(),
        parent: Some(torso_id),
        translation: Vec3::new(0.02, 0.34, 0.02),
        rotation: Quat::from_rotation_y(-0.24),
        scale: Vec3::ONE,
    })?;
    let head_id = asm.add_node(AssemblyNode {
        name: "SensorHead".to_string(),
        part_name: "sensor_housing".to_string(),
        parent: Some(neck_id),
        translation: Vec3::new(0.05, 0.16, 0.06),
        rotation: Quat::from_rotation_y(-0.32) * Quat::from_rotation_x(0.18),
        scale: Vec3::ONE,
    })?;
    asm.add_node(AssemblyNode {
        name: "SensorHood".to_string(),
        part_name: "sensor_hood".to_string(),
        parent: Some(head_id),
        translation: Vec3::new(0.0, 0.13, -0.04),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    asm.add_node(AssemblyNode {
        name: "CoaxialScope".to_string(),
        part_name: "scope_tube".to_string(),
        parent: Some(head_id),
        translation: Vec3::new(-0.17, 0.09, -0.04),
        rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        scale: Vec3::ONE,
    })?;
    asm.add_node(AssemblyNode {
        name: "OpticLens".to_string(),
        part_name: "optic_lens".to_string(),
        parent: Some(head_id),
        translation: Vec3::new(0.0, 0.0, 0.34),
        rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        scale: Vec3::ONE,
    })?;

    let flattened = asm.flatten_to_mesh()?;
    let render_tris = flattened.to_render_triangles(32.0);
    Ok(BakeTriMesh::from_render_tri_mesh(&render_tris))
}

/// Construct a sculpted high-relief dark-fantasy Ossified Brute bust via
/// sparse SDF remeshing & Surface Nets extraction.
fn build_ossified_brute_bust_mesh() -> Result<BakeTriMesh, String> {
    let mut field = SdfField::new();

    // Heavy hunched muscular chest & upper torso core.
    field.push(
        SdfBoolOp::Union,
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 0.52, 0.0),
            half_axes: Vec3::new(0.46, 0.42, 0.32),
        },
    );
    // Tapered waist plinth.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.10 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 0.18, -0.02),
            half_axes: Vec3::new(0.32, 0.22, 0.24),
        },
    );

    // Massive hunched deltoid shoulders & trapezius crest.
    for side in [-1.0_f32, 1.0_f32] {
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.10 },
            SdfPrimitive::Ellipsoid {
                center: Vec3::new(0.50 * side, 0.72, -0.02),
                half_axes: Vec3::new(0.24, 0.22, 0.23),
            },
        );
        // Sculpted protruding ossified rib arches along chest flanks.
        for rib in 0..3 {
            let ry = 0.34 + rib as f32 * 0.13;
            field.push(
                SdfBoolOp::SmoothUnion { blend: 0.035 },
                SdfPrimitive::Capsule {
                    start: Vec3::new(0.10 * side, ry, 0.29),
                    end: Vec3::new(0.42 * side, ry + 0.05, 0.06),
                    thickness: 0.052,
                },
            );
        }
        // Curved swept brow horns for high convex bone curvature.
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.04 },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(0.14 * side, 1.06, 0.08),
                end: Vec3::new(0.36 * side, 1.24, -0.04),
                start_thickness: 0.062,
                end_thickness: 0.024,
            },
        );
    }

    // Thick corded neck, skull cranium & heavy jutting jaw.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.09 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, 0.78, -0.02),
            end: Vec3::new(0.0, 0.98, 0.10),
            start_thickness: 0.21,
            end_thickness: 0.16,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.07 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 1.04, 0.12),
            half_axes: Vec3::new(0.19, 0.20, 0.21),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.05 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 0.91, 0.22),
            half_axes: Vec3::new(0.13, 0.09, 0.14),
        },
    );

    // Carve deep eye sockets for strong cavity AO & necrotic crevice darkening.
    let eye_socket_r = 0.065;
    for side in [-1.0_f32, 1.0_f32] {
        field.push(
            SdfBoolOp::SmoothSubtract { blend: 0.025 },
            SdfPrimitive::Sphere {
                center: Vec3::new(0.085 * side, 1.04, 0.30),
                extent: eye_socket_r,
            },
        );
    }

    let grid = SparseSdfGrid::sample_from_field(&field, 0.052, 3.0);
    let extracted = extract_surface_nets(&grid, Some(&field));
    if extracted.triangle_count() == 0 {
        return Err("ossified brute SDF extraction produced an empty mesh".to_string());
    }
    Ok(BakeTriMesh::from_extracted(&extracted))
}

/// Package a cached 3D review mesh together with newly baked [`BakedPbrMaps`]
/// into an in-memory `.glb` payload ready for [`rndr_motion::Model::read`].
pub fn build_review_model_glb(
    mesh: &CachedReviewMesh,
    pbr: &BakedPbrMaps,
) -> Result<Vec<u8>, String> {
    let combined_normal = combine_tangent_normals(&mesh.baked_maps, pbr);
    let ao_rgba8 = BakedMeshMaps::grayscale_rgba8(&mesh.baked_maps.ambient_occlusion);

    let maps = Maps {
        color: Some(Picture::new(encode_rgba8_png_stored(
            pbr.width,
            pbr.height,
            &pbr.albedo_rgba8,
        )?)?),
        bumps: Some(Picture::new(encode_rgba8_png_stored(
            pbr.width,
            pbr.height,
            &combined_normal,
        )?)?),
        surface: Some(Picture::new(encode_rgba8_png_stored(
            pbr.width,
            pbr.height,
            &pbr.metallic_roughness_rgba8,
        )?)?),
        shade: Some(Picture::new(encode_rgba8_png_stored(
            mesh.baked_maps.width,
            mesh.baked_maps.height,
            &ao_rgba8,
        )?)?),
        glow: None,
    };

    let skel = SkeletonTemplate {
        name: mesh.kind.collection_name().to_string(),
        bones: vec![
            BoneSpec::new("Root", None::<&str>, Vec3::ZERO),
            BoneSpec::new("Upper", Some("Root"), Vec3::new(0.0, 0.8, 0.0)),
        ],
    };

    let base_mesh = CreatureBaseMesh {
        positions: mesh.unwrapped_mesh.positions.clone(),
        normals: mesh.unwrapped_mesh.normals.clone(),
        uvs: mesh
            .unwrapped_mesh
            .uvs
            .iter()
            .map(|uv| Vec2::new(uv[0], uv[1]))
            .collect(),
        indices: mesh.unwrapped_mesh.indices.clone(),
        triangle_materials: mesh
            .unwrapped_mesh
            .triangle_materials
            .iter()
            .map(|&m| m as usize)
            .collect(),
    };

    let mut builder = CreatureBuilder::new(skel)
        .with_base_mesh(base_mesh)
        .with_material(
            CreatureMaterialSpec::new("ReviewSurface", vp3d::MATERIAL_WHITE, 1.0, 1.0)
                .with_maps(maps),
        );

    if mesh.kind == ReviewMeshKind::AxleMech {
        builder = builder
            .with_material(CreatureMaterialSpec::new(
                "GraphiteTrim",
                vp3d::GRAPHITE_TRIM,
                0.38,
                0.78,
            ))
            .with_material(CreatureMaterialSpec::new(
                "SensorOptic",
                vp3d::SENSOR_GLOW,
                0.12,
                0.10,
            ));
    }

    let mut character = builder.build()?;
    if mesh.kind == ReviewMeshKind::AxleMech {
        if let Some(sensor) = character.materials.get_mut(2) {
            sensor.glow = vp3d::SENSOR_GLOW;
        }
    }

    character.to_glb()
}

/// Build the 3D look-dev [`Scene3d`] hosting `model` with daylight-blue studio
/// skylight (matching classic look-dev finish review), 3-point lighting, and
/// auto-framed [`OrbitCamera`] at `orbit_yaw_deg`.
pub fn build_finish_review_scene(
    model: Arc<Model>,
    kind: ReviewMeshKind,
    orbit_yaw_deg: f32,
) -> Result<Scene3d, String> {
    let size = model.size();
    let max_dim = size.x.max(size.y).max(size.z).max(0.6);

    let mut project = Project::default();
    project
        .add_model(model, kind.collection_name(), Vec3::ZERO)
        .map_err(|err| format!("failed to add review model to 3D scene: {err:?}"))?;

    let camera = OrbitCamera {
        target: Vec3::new(0.0, size.y * 0.54, 0.04),
        yaw: orbit_yaw_deg.to_radians(),
        pitch: 0.16,
        distance: max_dim * 1.48,
        fov_y: 0.58,
        fit: 0.0,
        ortho_height: None,
    };

    let mut scene = project.document().scene(0.0, camera);

    let mut sky = Sky::new(SkyKind::Day);
    match kind {
        ReviewMeshKind::AxleMech => {
            sky.top = vp3d::MECH_SKY_TOP;
            sky.horizon = vp3d::MECH_SKY_HORIZON;
            sky.ground = vp3d::MECH_SKY_GROUND;
            sky.fog = 0.08;
        }
        ReviewMeshKind::OssifiedBrute => {
            sky.top = vp3d::BRUTE_SKY_TOP;
            sky.horizon = vp3d::BRUTE_SKY_HORIZON;
            sky.ground = vp3d::BRUTE_SKY_GROUND;
            sky.fog = 0.12;
        }
    }
    scene.sky = Some(sky);

    scene.light = Light {
        color: vp3d::KEY_SUN,
        intensity: 1.25,
        ambient: 0.42,
        softness: 0.04,
        ..Light::default()
    }
    .at_angles([32.0, 52.0]);

    scene.lights = vec![
        LocalLight::spot(
            Vec3::new(2.2, 3.6, 2.8),
            Vec3::new(0.0, size.y * 0.55, 0.0) - Vec3::new(2.2, 3.6, 2.8),
            vp3d::KEY_SPOT,
            15.0,
            12.0,
            0.42,
            0.85,
        ),
        LocalLight::point(Vec3::new(-2.6, 1.4, 1.6), vp3d::WARM_BOUNCE, 10.5, 9.0),
        LocalLight::spot(
            Vec3::new(-1.8, 2.4, -2.5),
            Vec3::new(0.0, size.y * 0.55, 0.0) - Vec3::new(-1.8, 2.4, -2.5),
            vp3d::COOL_RIM,
            14.0,
            10.0,
            0.40,
            0.86,
        ),
        LocalLight::point(Vec3::new(0.4, 1.1, 3.0), vp3d::FRONT_FILL, 4.5, 8.5).without_shadows(),
    ];

    scene.floor = Floor::None;
    scene.ao_strength = 0.65;
    scene.ssr_strength = 0.28;
    scene.exposure = 0.12;
    scene.view_mode = ViewMode::Lit;
    scene.post = PostProcess::cinematic();
    scene.camera_cut = true;

    // Subtle matte turntable disc directly beneath the look-dev hero asset.
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, -0.025, 0.0),
        scale: Vec3::new(max_dim * 1.15, 0.05, max_dim * 1.15),
        color: vp3d::TURNTABLE_DECK,
        look: Look {
            metallic: 0.22,
            roughness: Some(0.54),
            shine: 0.35,
            ..Look::default()
        },
        ..Cube::default()
    });

    Ok(scene)
}

fn combine_tangent_normals(baked: &BakedMeshMaps, pbr: &BakedPbrMaps) -> Vec<u8> {
    let mat_normals = pbr.bake_normal_map();
    let baked_normals = baked.tangent_normal_rgba8();
    let total = (pbr.width as usize).saturating_mul(pbr.height as usize);
    if baked_normals.len() < total * 4 || mat_normals.len() < total * 4 {
        return mat_normals;
    }

    let mut out = vec![0u8; total * 4];
    let (base_px, _) = baked_normals.as_chunks::<4>();
    let (det_px, _) = mat_normals.as_chunks::<4>();
    let (out_px, _) = out.as_chunks_mut::<4>();

    for i in 0..total {
        let bx = (base_px[i][0] as f32 / 255.0) * 2.0 - 1.0;
        let by = (base_px[i][1] as f32 / 255.0) * 2.0 - 1.0;
        let bz = (base_px[i][2] as f32 / 255.0) * 2.0 - 1.0;

        let dx = (det_px[i][0] as f32 / 255.0) * 2.0 - 1.0;
        let dy = (det_px[i][1] as f32 / 255.0) * 2.0 - 1.0;
        let dz = (det_px[i][2] as f32 / 255.0) * 2.0 - 1.0;

        // UDN tangent-space normal blend preserving both mesh curvature and micro-bump.
        let n = Vec3::new(bx + dx, by + dy, (bz * dz).max(0.05)).normalize_or(Vec3::Z);
        out_px[i] = [
            encode_u8(n.x * 0.5 + 0.5),
            encode_u8(n.y * 0.5 + 0.5),
            encode_u8(n.z * 0.5 + 0.5),
            255,
        ];
    }
    out
}

/// Pure-Rust, zero-dependency spec-compliant RGBA8 PNG encoder using zlib
/// uncompressed stored deflate blocks so GLB texture embedding works both with
/// and without `--features export`.
fn encode_rgba8_png_stored(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| "PNG row dimensions overflowed".to_string())?;
    let expected = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(|| "PNG buffer dimensions overflowed".to_string())?;
    if width == 0 || height == 0 || rgba.len() < expected {
        return Err("invalid RGBA8 buffer dimensions for PNG encoding".to_string());
    }

    let raw_len = (row_bytes + 1) * (height as usize);
    let mut raw = Vec::with_capacity(raw_len);
    for y in 0..height as usize {
        raw.push(0u8); // Filter type 0 (None).
        let start = y * row_bytes;
        raw.extend_from_slice(&rgba[start..start + row_bytes]);
    }

    // Wrap raw scanlines in a valid zlib stream of stored (non-compressed) deflate blocks.
    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65535 + 1) * 5 + 6);
    zlib.push(0x78); // CMF: deflate, 32K window.
    zlib.push(0x01); // FLG: no dict, check bits valid (0x7801 % 31 == 0).

    let mut offset = 0usize;
    while offset < raw.len() {
        let remain = raw.len() - offset;
        let block_len = remain.min(65535);
        let is_final = u8::from(offset + block_len >= raw.len());
        zlib.push(is_final);
        let len_u16 = block_len as u16;
        let nlen_u16 = !len_u16;
        zlib.extend_from_slice(&len_u16.to_le_bytes());
        zlib.extend_from_slice(&nlen_u16.to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + block_len]);
        offset += block_len;
    }

    // Adler-32 checksum over raw scanlines.
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in &raw {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());

    let mut out = Vec::with_capacity(zlib.len() + 64);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // Bit depth 8.
    ihdr[9] = 6; // Color type RGBA.
    ihdr[10] = 0;
    ihdr[11] = 0;
    ihdr[12] = 0;
    push_png_chunk(&mut out, *b"IHDR", &ihdr);
    push_png_chunk(&mut out, *b"IDAT", &zlib);
    push_png_chunk(&mut out, *b"IEND", &[]);
    Ok(out)
}

fn push_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut crc = 0xFFFF_FFFFu32;
    for &b in kind.iter().chain(data.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

// =============================================================================
// HIERARCHICAL MATERIAL GRAPH AUTO-LAYOUT ENGINE
// =============================================================================

/// Semantic stage column of a node card inside [`NodeGraphLayout`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeCategory {
    /// Baked mesh geometry input mask (`Curvature`, `AO`, `WorldNormal`,
    /// `WorldPos`, `Thickness`).
    GeometryInput,
    /// Procedural [`SmartMask`] generator driving layer coverage.
    SmartMask,
    /// Per-layer PBR surface source (`BaseColor`, `Roughness`, `Metallic`, `Height`).
    LayerSurface,
    /// Compositing [`StackBlendMode`] cascade node combining base, top, and mask.
    LayerBlend,
    /// Terminal [`rndr_motion::MatNode::PbrOutput`] sink card.
    PbrOutput,
}

/// Typed data socket classification for node ports and connecting wires.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PortKind {
    /// Baked mesh geometry channel (`Curvature`, `AO`, `Normal`, `Pos`, `Thickness`).
    Geometry,
    /// Scalar coverage mask (`[0, 1]`).
    Mask,
    /// RGB/PBR material color or packed layer channels.
    Color,
    /// Scalar PBR channel (`Metallic`, `Roughness`, `Height`).
    Scalar,
}

/// Positioned input or output socket on a [`GraphNodeCard`].
#[derive(Clone, Debug, PartialEq)]
pub struct NodePort {
    /// Human-readable socket label.
    pub name: String,
    /// Data type controlling port and wire color coding.
    pub kind: PortKind,
    /// Socket center `[x, y]` in graph layout coordinates.
    pub pos: [f32; 2],
}

/// Positioned, non-overlapping node card inside [`NodeGraphLayout`].
#[derive(Clone, Debug, PartialEq)]
pub struct GraphNodeCard {
    /// Zero-based index inside [`NodeGraphLayout::nodes`].
    pub id: usize,
    /// Semantic category controlling column placement and header accent color.
    pub category: NodeCategory,
    /// Primary node title shown in the card header.
    pub title: String,
    /// Secondary parameter summary shown in the card body.
    pub subtitle: String,
    /// Optional index into [`MaterialStack::layers`] linked to this card.
    pub layer_index: Option<usize>,
    /// Whether this node participates in the active compiled material.
    pub enabled: bool,
    /// Non-overlapping bounding box in graph layout coordinates.
    pub rect: Rect,
    /// Input sockets arranged along the left edge of [`Self::rect`].
    pub inputs: Vec<NodePort>,
    /// Output sockets arranged along the right edge of [`Self::rect`].
    pub outputs: Vec<NodePort>,
    /// Optional material base-color swatch rendered inside [`NodeCategory::LayerSurface`] cards.
    pub swatch: Option<LinearRgb>,
}

/// Smooth cubic Bezier wire connecting an output socket to an input socket.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphWire {
    /// Source node index in [`NodeGraphLayout::nodes`].
    pub from_node: usize,
    /// Source output port index in [`GraphNodeCard::outputs`].
    pub from_port: usize,
    /// Destination node index in [`NodeGraphLayout::nodes`].
    pub to_node: usize,
    /// Destination input port index in [`GraphNodeCard::inputs`].
    pub to_port: usize,
    /// Semantic data type controlling wire stroke color.
    pub kind: PortKind,
    /// Start point `[x, y]`.
    pub p0: [f32; 2],
    /// First cubic Bezier control point `[x, y]`.
    pub c1: [f32; 2],
    /// Second cubic Bezier control point `[x, y]`.
    pub c2: [f32; 2],
    /// End point `[x, y]`.
    pub p1: [f32; 2],
    /// Optional layer index associated with this connection for active highlighting.
    pub layer_index: Option<usize>,
    /// Whether the destination layer is enabled.
    pub enabled: bool,
}

/// Complete layered DAG layout compiled from a [`MaterialStack`], ready for
/// vector rendering via [`rndr_paint::Canvas`].
#[derive(Clone, Debug, PartialEq)]
pub struct NodeGraphLayout {
    /// All laid-out non-overlapping node cards.
    pub nodes: Vec<GraphNodeCard>,
    /// Cubic Bezier wires linking typed output ports to input ports.
    pub wires: Vec<GraphWire>,
    /// Tight bounding rectangle encompassing all node cards with margin.
    pub bounds: Rect,
    /// Exact low-level [`rndr_motion::MaterialGraph::node_count`] validated from
    /// [`MaterialStack::compile_to_material_graph`].
    pub compiled_node_count: usize,
    /// Active global [`MaterialStack::patina_strength`] reflected in layer opacities.
    pub patina_strength: f32,
}

/// Geometry mask dependencies extracted recursively from a [`SmartMask`].
#[derive(Clone, Copy, Debug, Default)]
struct GeoDeps {
    curvature: bool,
    ao: bool,
    world_normal: bool,
    world_pos: bool,
    thickness: bool,
}

impl GeoDeps {
    fn from_mask(mask: &SmartMask) -> Self {
        let mut deps = Self::default();
        deps.collect(mask);
        deps
    }

    fn collect(&mut self, mask: &SmartMask) {
        match mask {
            SmartMask::Full
            | SmartMask::Uniform(_)
            | SmartMask::FabricWeave { .. }
            | SmartMask::Decal { .. } => {}
            SmartMask::ChamferWear { .. } | SmartMask::ChippedPaint { .. } => {
                self.curvature = true;
                self.world_pos = true;
            }
            SmartMask::RecessGrime { .. } => {
                self.ao = true;
                self.curvature = true;
                self.world_pos = true;
            }
            SmartMask::TopDust { .. } => {
                self.world_normal = true;
                self.world_pos = true;
            }
            SmartMask::SubsurfaceThin { .. } => {
                self.thickness = true;
            }
            SmartMask::TriplanarNoise { .. } => {
                self.world_pos = true;
                self.world_normal = true;
            }
            SmartMask::HeightBand { .. } | SmartMask::HeightGradient { .. } => {
                self.world_pos = true;
            }
            SmartMask::Cavity { .. } | SmartMask::Occlusion { .. } => {
                self.ao = true;
                self.curvature = true;
            }
            SmartMask::Convexity { .. } | SmartMask::Concavity { .. } => {
                self.curvature = true;
            }
            SmartMask::Voronoi { .. } => {}
            SmartMask::Streaks { .. } => {
                self.world_pos = true;
            }
            SmartMask::Invert(inner)
            | SmartMask::Levels { input: inner, .. }
            | SmartMask::Breakup { input: inner, .. } => self.collect(inner),
            SmartMask::Multiply(a, b)
            | SmartMask::Max(a, b)
            | SmartMask::Add(a, b)
            | SmartMask::Subtract(a, b)
            | SmartMask::Min(a, b) => {
                self.collect(a);
                self.collect(b);
            }
        }
    }
}

impl NodeGraphLayout {
    /// Compile and validate `stack` via [`MaterialStack::compile_to_material_graph`]
    /// and construct a clean, non-overlapping 5-column hierarchical node graph
    /// reflecting [`MaterialStack::effective_layer_opacity`] and
    /// [`MaterialStack::patina_strength`].
    pub fn from_stack(stack: &MaterialStack) -> Result<Self, String> {
        let compiled = stack.compile_to_material_graph()?;
        let compiled_node_count = compiled.node_count();

        let mut nodes = Vec::new();
        let mut wires = Vec::new();

        const TOP_Y: f32 = 44.0;
        const COL_X: [f32; 5] = [24.0, 224.0, 444.0, 676.0, 896.0];
        const COL_W: [f32; 5] = [148.0, 166.0, 178.0, 166.0, 166.0];
        const CARD_H: f32 = 66.0;
        const ROW_STEP: f32 = 84.0;
        const GEO_H: f32 = 58.0;
        const GEO_STEP: f32 = 76.0;

        // Column 0: 5 baked mesh geometry mask inputs.
        let geo_specs = [
            ("Curvature", "Convex >0.5 · Concave <0.5"),
            ("Ambient Occl.", "Crevice visibility 0..1"),
            ("World Normal", "Upward slope · Triplanar"),
            ("World Pos", "3D seamless noise · Y band"),
            ("Thickness", "Thin fins / ears SSS"),
        ];
        let layer_count = stack.layers.len().max(1);
        let stack_span = (layer_count as f32 - 1.0) * ROW_STEP + CARD_H;
        let geo_span = (geo_specs.len() as f32 - 1.0) * GEO_STEP + GEO_H;
        let geo_y0 = TOP_Y + ((stack_span - geo_span) * 0.5).max(0.0);

        let mut geo_ids = [0usize; 5];
        for (idx, (title, sub)) in geo_specs.iter().enumerate() {
            let y = geo_y0 + idx as f32 * GEO_STEP;
            let rect = Rect {
                x: COL_X[0],
                y,
                w: COL_W[0],
                h: GEO_H,
            };
            let id = nodes.len();
            geo_ids[idx] = id;
            nodes.push(GraphNodeCard {
                id,
                category: NodeCategory::GeometryInput,
                title: (*title).to_string(),
                subtitle: (*sub).to_string(),
                layer_index: None,
                enabled: true,
                rect,
                inputs: Vec::new(),
                outputs: vec![NodePort {
                    name: "Out".to_string(),
                    kind: PortKind::Geometry,
                    pos: [rect.x + rect.w, rect.y + rect.h * 0.56],
                }],
                swatch: None,
            });
        }

        // Columns 1, 2, 3: per-layer SmartMask, LayerSurface, and LayerBlend cascade.
        let mut prev_blend_node: Option<usize> = None;

        for (layer_idx, layer) in stack.layers.iter().enumerate() {
            let y = TOP_Y + layer_idx as f32 * ROW_STEP;
            let eff_opacity = stack.effective_layer_opacity(layer_idx, layer);
            let active = layer.enabled && eff_opacity > 1e-4;

            // Column 1: SmartMask card.
            let mask_rect = Rect {
                x: COL_X[1],
                y,
                w: COL_W[1],
                h: CARD_H,
            };
            let mask_id = nodes.len();
            let deps = GeoDeps::from_mask(&layer.mask);
            let mut mask_inputs = Vec::new();
            let dep_flags = [
                (deps.curvature, geo_ids[0], "Curv"),
                (deps.ao, geo_ids[1], "AO"),
                (deps.world_normal, geo_ids[2], "Nrm"),
                (deps.world_pos, geo_ids[3], "Pos"),
                (deps.thickness, geo_ids[4], "Thk"),
            ];
            let active_dep_count = dep_flags.iter().filter(|d| d.0).count();
            let mut dep_slot = 0usize;
            for (used, geo_node_id, port_name) in dep_flags {
                if !used {
                    continue;
                }
                let py = distribute_port_y(mask_rect, dep_slot, active_dep_count);
                let in_port_idx = mask_inputs.len();
                mask_inputs.push(NodePort {
                    name: port_name.to_string(),
                    kind: PortKind::Geometry,
                    pos: [mask_rect.x, py],
                });
                let from_pos = nodes[geo_node_id].outputs[0].pos;
                wires.push(make_wire(
                    geo_node_id,
                    0,
                    mask_id,
                    in_port_idx,
                    PortKind::Geometry,
                    from_pos,
                    [mask_rect.x, py],
                    Some(layer_idx),
                    active,
                ));
                dep_slot += 1;
            }

            let mask_out_pos = [mask_rect.x + mask_rect.w, mask_rect.y + mask_rect.h * 0.62];
            nodes.push(GraphNodeCard {
                id: mask_id,
                category: NodeCategory::SmartMask,
                title: smart_mask_tag(&layer.mask).to_string(),
                subtitle: smart_mask_compact_params(&layer.mask),
                layer_index: Some(layer_idx),
                enabled: active,
                rect: mask_rect,
                inputs: mask_inputs,
                outputs: vec![NodePort {
                    name: "Mask".to_string(),
                    kind: PortKind::Mask,
                    pos: mask_out_pos,
                }],
                swatch: None,
            });

            // Column 2: LayerSurface PBR card.
            let surf_rect = Rect {
                x: COL_X[2],
                y,
                w: COL_W[2],
                h: CARD_H,
            };
            let surf_id = nodes.len();
            let surf_out_pos = [surf_rect.x + surf_rect.w, surf_rect.y + surf_rect.h * 0.60];
            nodes.push(GraphNodeCard {
                id: surf_id,
                category: NodeCategory::LayerSurface,
                title: truncate_label(&layer.name, 20),
                subtitle: format!(
                    "R {:.2} · M {:.2} · H {:+.2}",
                    layer.surface.roughness, layer.surface.metallic, layer.surface.height_offset
                ),
                layer_index: Some(layer_idx),
                enabled: active,
                rect: surf_rect,
                inputs: Vec::new(),
                outputs: vec![NodePort {
                    name: "PBR".to_string(),
                    kind: PortKind::Color,
                    pos: surf_out_pos,
                }],
                swatch: Some(layer.surface.base_color),
            });

            // Column 3: LayerBlend card showing effective patina-scaled opacity.
            let blend_rect = Rect {
                x: COL_X[3],
                y,
                w: COL_W[3],
                h: CARD_H,
            };
            let blend_id = nodes.len();
            let eff_pct = (eff_opacity * 100.0).round() as u32;
            let blend_title = if layer_idx == 0 {
                format!("Base · {eff_pct}%")
            } else {
                format!("{} · {eff_pct}%", blend_mode_label(layer.blend_mode))
            };
            let blend_sub = if active {
                format!("L{} Composite", layer_idx + 1)
            } else if !layer.enabled {
                format!("L{} Muted", layer_idx + 1)
            } else {
                format!("L{} Base Finish (0%)", layer_idx + 1)
            };

            let mut blend_inputs = Vec::new();
            let (base_port_idx, top_port_idx, mask_port_idx) = if prev_blend_node.is_some() {
                let p_base = [blend_rect.x, distribute_port_y(blend_rect, 0, 3)];
                let p_top = [blend_rect.x, distribute_port_y(blend_rect, 1, 3)];
                let p_mask = [blend_rect.x, distribute_port_y(blend_rect, 2, 3)];
                blend_inputs.push(NodePort {
                    name: "Base".to_string(),
                    kind: PortKind::Color,
                    pos: p_base,
                });
                blend_inputs.push(NodePort {
                    name: "Top".to_string(),
                    kind: PortKind::Color,
                    pos: p_top,
                });
                blend_inputs.push(NodePort {
                    name: "Mask".to_string(),
                    kind: PortKind::Mask,
                    pos: p_mask,
                });
                (Some(0), 1, 2)
            } else {
                let p_top = [blend_rect.x, distribute_port_y(blend_rect, 0, 2)];
                let p_mask = [blend_rect.x, distribute_port_y(blend_rect, 1, 2)];
                blend_inputs.push(NodePort {
                    name: "Top".to_string(),
                    kind: PortKind::Color,
                    pos: p_top,
                });
                blend_inputs.push(NodePort {
                    name: "Mask".to_string(),
                    kind: PortKind::Mask,
                    pos: p_mask,
                });
                (None, 0, 1)
            };

            let blend_out_pos = [
                blend_rect.x + blend_rect.w,
                blend_rect.y + blend_rect.h * 0.58,
            ];

            if let (Some(prev_id), Some(b_idx)) = (prev_blend_node, base_port_idx) {
                let from_pos = nodes[prev_id].outputs[0].pos;
                let to_pos = blend_inputs[b_idx].pos;
                wires.push(make_wire(
                    prev_id,
                    0,
                    blend_id,
                    b_idx,
                    PortKind::Color,
                    from_pos,
                    to_pos,
                    Some(layer_idx),
                    active,
                ));
            }
            wires.push(make_wire(
                surf_id,
                0,
                blend_id,
                top_port_idx,
                PortKind::Color,
                surf_out_pos,
                blend_inputs[top_port_idx].pos,
                Some(layer_idx),
                active,
            ));
            wires.push(make_wire(
                mask_id,
                0,
                blend_id,
                mask_port_idx,
                PortKind::Mask,
                mask_out_pos,
                blend_inputs[mask_port_idx].pos,
                Some(layer_idx),
                active,
            ));

            nodes.push(GraphNodeCard {
                id: blend_id,
                category: NodeCategory::LayerBlend,
                title: blend_title,
                subtitle: blend_sub,
                layer_index: Some(layer_idx),
                enabled: active,
                rect: blend_rect,
                inputs: blend_inputs,
                outputs: vec![NodePort {
                    name: "Out".to_string(),
                    kind: PortKind::Color,
                    pos: blend_out_pos,
                }],
                swatch: None,
            });
            prev_blend_node = Some(blend_id);
        }

        // Column 4: Terminal PBR Output Sink card vertically centered against the stack.
        let out_h = 156.0;
        let out_y = TOP_Y + ((stack_span - out_h) * 0.5).max(0.0);
        let out_rect = Rect {
            x: COL_X[4],
            y: out_y,
            w: COL_W[4],
            h: out_h,
        };
        let out_port_zone = Rect {
            x: out_rect.x,
            y: out_rect.y,
            w: out_rect.w,
            h: out_rect.h - 26.0,
        };
        let out_id = nodes.len();
        let out_specs = [
            ("Base Color", PortKind::Color),
            ("Metallic", PortKind::Scalar),
            ("Roughness", PortKind::Scalar),
            ("Height/Nrm", PortKind::Scalar),
        ];
        let mut out_inputs = Vec::with_capacity(out_specs.len());
        for (idx, (name, kind)) in out_specs.iter().enumerate() {
            let py = distribute_port_y(out_port_zone, idx, out_specs.len());
            out_inputs.push(NodePort {
                name: (*name).to_string(),
                kind: *kind,
                pos: [out_rect.x, py],
            });
            if let Some(last_blend) = prev_blend_node {
                let from_pos = nodes[last_blend].outputs[0].pos;
                wires.push(make_wire(
                    last_blend,
                    0,
                    out_id,
                    idx,
                    *kind,
                    from_pos,
                    [out_rect.x, py],
                    None,
                    true,
                ));
            }
        }

        let patina_pct = (stack.patina_strength.clamp(0.0, 1.0) * 100.0).round() as u32;
        nodes.push(GraphNodeCard {
            id: out_id,
            category: NodeCategory::PbrOutput,
            title: "PBR OUTPUT".to_string(),
            subtitle: format!("Patina {patina_pct}% · {compiled_node_count} ops"),
            layer_index: None,
            enabled: true,
            rect: out_rect,
            inputs: out_inputs,
            outputs: Vec::new(),
            swatch: None,
        });

        let bounds = compute_graph_bounds(&nodes);
        Ok(Self {
            nodes,
            wires,
            bounds,
            compiled_node_count,
            patina_strength: stack.patina_strength,
        })
    }
}

fn distribute_port_y(rect: Rect, index: usize, count: usize) -> f32 {
    let header_h = 24.0;
    let body_top = rect.y + header_h + 6.0;
    let body_h = (rect.h - header_h - 12.0).max(8.0);
    if count <= 1 {
        body_top + body_h * 0.5
    } else {
        body_top + body_h * (index as f32 / (count - 1) as f32)
    }
}

#[allow(clippy::too_many_arguments)]
fn make_wire(
    from_node: usize,
    from_port: usize,
    to_node: usize,
    to_port: usize,
    kind: PortKind,
    p0: [f32; 2],
    p1: [f32; 2],
    layer_index: Option<usize>,
    enabled: bool,
) -> GraphWire {
    let dx = (p1[0] - p0[0]).abs();
    let handle = (dx * 0.46).max(28.0);
    GraphWire {
        from_node,
        from_port,
        to_node,
        to_port,
        kind,
        p0,
        c1: [p0[0] + handle, p0[1]],
        c2: [p1[0] - handle, p1[1]],
        p1,
        layer_index,
        enabled,
    }
}

fn compute_graph_bounds(nodes: &[GraphNodeCard]) -> Rect {
    if nodes.is_empty() {
        return Rect {
            x: 0.0,
            y: 0.0,
            w: 1080.0,
            h: 560.0,
        };
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for node in nodes {
        min_x = min_x.min(node.rect.x);
        min_y = min_y.min(node.rect.y - 26.0);
        max_x = max_x.max(node.rect.x + node.rect.w);
        max_y = max_y.max(node.rect.y + node.rect.h);
    }
    let margin = 20.0;
    Rect {
        x: (min_x - margin).min(0.0),
        y: (min_y - margin).min(0.0),
        w: (max_x - min_x + margin * 2.0).max(200.0),
        h: (max_y - min_y + margin * 2.0).max(160.0),
    }
}

/// Return a compact tag name for a [`SmartMask`] variant.
pub fn smart_mask_tag(mask: &SmartMask) -> &'static str {
    match mask {
        SmartMask::Full => "Full",
        SmartMask::Uniform(_) => "Uniform",
        SmartMask::ChamferWear { .. } => "ChamferWear",
        SmartMask::ChippedPaint { .. } => "ChippedPaint",
        SmartMask::RecessGrime { .. } => "RecessGrime",
        SmartMask::TopDust { .. } => "TopDust",
        SmartMask::SubsurfaceThin { .. } => "SubsurfaceThin",
        SmartMask::TriplanarNoise { .. } => "TriplanarNoise",
        SmartMask::FabricWeave { .. } => "FabricWeave",
        SmartMask::Decal { .. } => "Decal",
        SmartMask::HeightBand { .. } => "HeightBand",
        SmartMask::Invert(_) => "Invert",
        SmartMask::Multiply(a, _) => match a.as_ref() {
            SmartMask::Decal { .. } => "WornDecal",
            _ => "MultiplyMask",
        },
        SmartMask::Max(a, _) => match a.as_ref() {
            SmartMask::HeightBand { .. } => "Mud+Recess",
            _ => "MaxMask",
        },
        SmartMask::Cavity { .. } => "Cavity",
        SmartMask::Convexity { .. } => "Convexity",
        SmartMask::Concavity { .. } => "Concavity",
        SmartMask::Occlusion { .. } => "Occlusion",
        SmartMask::HeightGradient { .. } => "HeightGradient",
        SmartMask::Voronoi { .. } => "Voronoi",
        SmartMask::Streaks { .. } => "Streaks",
        SmartMask::Add(_, _) => "AddMask",
        SmartMask::Subtract(_, _) => "SubtractMask",
        SmartMask::Min(_, _) => "MinMask",
        SmartMask::Levels { .. } => "Levels",
        SmartMask::Breakup { .. } => "Breakup",
    }
}

/// Return a concise single-line parameter summary for a [`SmartMask`].
pub fn smart_mask_compact_params(mask: &SmartMask) -> String {
    match mask {
        SmartMask::Full => "Coverage 100%".to_string(),
        SmartMask::Uniform(v) => format!("Const {:.2}", v),
        SmartMask::ChamferWear {
            curvature_threshold,
            scratch_scale,
            ..
        } => format!("Curv > {curvature_threshold:.2} · Scr {scratch_scale:.0}"),
        SmartMask::ChippedPaint {
            curvature_threshold,
            chip_scale,
            ..
        } => format!("Curv > {curvature_threshold:.2} · Chip {chip_scale:.0}"),
        SmartMask::RecessGrime {
            ao_weight,
            curvature_weight,
            ..
        } => format!("AO {ao_weight:.2} · Cav {curvature_weight:.2}"),
        SmartMask::TopDust {
            normal_threshold,
            breakup_scale,
            ..
        } => format!("Ny > {normal_threshold:.2} · Noise {breakup_scale:.1}"),
        SmartMask::SubsurfaceThin {
            max_thickness,
            softness,
        } => format!("Thk < {max_thickness:.2} · Soft {softness:.2}"),
        SmartMask::TriplanarNoise { scale, octaves, .. } => {
            format!("Scale {scale:.0} · {octaves} oct")
        }
        SmartMask::FabricWeave {
            warp_scale,
            weft_scale,
            ..
        } => format!("Warp {warp_scale:.0} × Weft {weft_scale:.0}"),
        SmartMask::Decal { size, .. } => format!("UV {:.2} × {:.2}", size[0], size[1]),
        SmartMask::HeightBand { min_y, max_y, .. } => format!("Y [{min_y:.2}, {max_y:.2}]"),
        SmartMask::Invert(inner) => format!("1 - {}", smart_mask_tag(inner)),
        SmartMask::Multiply(a, b) => {
            format!("{} × {}", smart_mask_tag(a), smart_mask_tag(b))
        }
        SmartMask::Max(a, b) => format!("max({}, {})", smart_mask_tag(a), smart_mask_tag(b)),
        SmartMask::Cavity {
            ao_weight,
            curvature_weight,
            ..
        } => format!("AO {ao_weight:.2} · Cav {curvature_weight:.2}"),
        SmartMask::Convexity {
            threshold,
            sharpness,
        } => format!("Curv > {threshold:.2} · sharp {sharpness:.1}"),
        SmartMask::Concavity {
            threshold,
            sharpness,
        } => format!("Curv < {threshold:.2} · sharp {sharpness:.1}"),
        SmartMask::Occlusion { contrast } => format!("1-AO · pow {contrast:.2}"),
        SmartMask::HeightGradient { from_y, to_y } => format!("Y {from_y:.2} → {to_y:.2}"),
        SmartMask::Voronoi { scale, edges, .. } => {
            format!(
                "Cells {scale:.0} · {}",
                if *edges { "edges" } else { "fill" }
            )
        }
        SmartMask::Streaks { scale, stretch, .. } => {
            format!("Scale {scale:.1} · stretch {stretch:.1}")
        }
        SmartMask::Add(a, b) => format!("{} + {}", smart_mask_tag(a), smart_mask_tag(b)),
        SmartMask::Subtract(a, b) => format!("{} - {}", smart_mask_tag(a), smart_mask_tag(b)),
        SmartMask::Min(a, b) => format!("min({}, {})", smart_mask_tag(a), smart_mask_tag(b)),
        SmartMask::Levels {
            input, low, high, ..
        } => format!("{} · [{low:.2}, {high:.2}]", smart_mask_tag(input)),
        SmartMask::Breakup {
            input,
            scale,
            amount,
            ..
        } => format!("{} · noise {scale:.1} ({amount:.2})", smart_mask_tag(input)),
    }
}

/// Return a detailed multi-parameter breakdown string for the selected layer
/// inspector.
pub fn smart_mask_detail(mask: &SmartMask) -> String {
    match mask {
        SmartMask::Full => "Full (1.0 coverage across entire surface)".to_string(),
        SmartMask::Uniform(v) => format!("Uniform ({v:.2} constant weight)"),
        SmartMask::ChamferWear {
            curvature_threshold,
            sharpness,
            scratch_scale,
            scratch_contrast,
            ..
        } => format!(
            "ChamferWear · thresh {curvature_threshold:.2} · sharp {sharpness:.1} · scratch {scratch_scale:.0} ({scratch_contrast:.2})"
        ),
        SmartMask::ChippedPaint {
            curvature_threshold,
            sharpness,
            chip_scale,
            chip_threshold,
            ..
        } => format!(
            "ChippedPaint · curv {curvature_threshold:.2} · sharp {sharpness:.1} · voronoi {chip_scale:.0} (cut {chip_threshold:.2})"
        ),
        SmartMask::RecessGrime {
            ao_weight,
            curvature_weight,
            contrast,
            breakup_scale,
            ..
        } => format!(
            "RecessGrime · AO {ao_weight:.2} · cav {curvature_weight:.2} · pow {contrast:.2} · breakup {breakup_scale:.1}"
        ),
        SmartMask::TopDust {
            normal_threshold,
            sharpness,
            breakup_scale,
            ..
        } => format!(
            "TopDust · Ny > {normal_threshold:.2} · sharp {sharpness:.1} · breakup {breakup_scale:.1}"
        ),
        SmartMask::SubsurfaceThin {
            max_thickness,
            softness,
        } => format!("SubsurfaceThin · max_thk {max_thickness:.2} · softness {softness:.2}"),
        SmartMask::TriplanarNoise {
            scale,
            blend_sharpness,
            octaves,
            ..
        } => format!("TriplanarNoise · scale {scale:.1} · sharp {blend_sharpness:.1} · {octaves} oct"),
        SmartMask::FabricWeave {
            warp_scale,
            weft_scale,
            thread_contrast,
        } => format!(
            "FabricWeave · warp {warp_scale:.0} · weft {weft_scale:.0} · relief {thread_contrast:.2}"
        ),
        SmartMask::Decal {
            center,
            size,
            edge_hardness,
            ..
        } => format!(
            "Decal · ctr ({:.2},{:.2}) · size {:.2}×{:.2} · hard {edge_hardness:.2}",
            center[0], center[1], size[0], size[1]
        ),
        SmartMask::HeightBand {
            min_y,
            max_y,
            softness,
        } => format!("HeightBand · Y [{min_y:.2}, {max_y:.2}] · feather {softness:.2}"),
        SmartMask::Invert(inner) => format!("Invert({})", smart_mask_compact_params(inner)),
        SmartMask::Multiply(a, b) => {
            format!("Multiply({} × {})", smart_mask_tag(a), smart_mask_tag(b))
        }
        SmartMask::Max(a, b) => format!("Max({}, {})", smart_mask_tag(a), smart_mask_tag(b)),
        other => smart_mask_compact_params(other),
    }
}

/// Short display label for a [`StackBlendMode`].
#[inline]
pub const fn blend_mode_label(mode: StackBlendMode) -> &'static str {
    match mode {
        StackBlendMode::Normal => "Normal",
        StackBlendMode::Multiply => "Multiply",
        StackBlendMode::Screen => "Screen",
        StackBlendMode::Overlay => "Overlay",
        StackBlendMode::Add => "Add",
        StackBlendMode::Darken => "Darken",
        StackBlendMode::Lighten => "Lighten",
    }
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in text.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}
