//! Headless PBR shaderball preview renderer, analytical shaderball geometry
//! mask generator, material presets, and hierarchical [`rndr_motion::MaterialGraph`]
//! auto-layout engine for the RNDR Material Studio.

use std::f32::consts::PI;

use glam::Vec3;
use rndr_core::Rect;
use rndr_motion::{BakedPbrMaps, GeometryMasks};
use rndr_pipeline::{
    LayerSurface, LinearRgb, MaterialLayer, MaterialStack, SmartMask, StackBlendMode,
};

/// Default square texture resolution used when baking shaderball geometry masks
/// and PBR maps inside the interactive Material Studio.
pub const DEFAULT_BAKE_SIZE: u32 = 256;

/// Curated production PBR material presets inspectable in the Material Studio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaterialPreset {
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
    pub const ALL: [Self; 3] = [
        Self::WornRobotArmor,
        Self::OrganicCreatureHide,
        Self::TacticalWovenCloth,
    ];

    /// CLI and serialization slug (`"robot"`, `"creature"`, `"cloth"`).
    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::WornRobotArmor => "robot",
            Self::OrganicCreatureHide => "creature",
            Self::TacticalWovenCloth => "cloth",
        }
    }

    /// Parse a CLI or config preset slug case-insensitively.
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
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
            Self::WornRobotArmor => "Worn Robot Armor",
            Self::OrganicCreatureHide => "Organic Creature Hide",
            Self::TacticalWovenCloth => "Tactical Woven Cloth",
        }
    }

    /// Compact button label for header preset pills.
    #[inline]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::WornRobotArmor => "ROBOT ARMOR",
            Self::OrganicCreatureHide => "CREATURE HIDE",
            Self::TacticalWovenCloth => "WOVEN CLOTH",
        }
    }

    /// Return the next preset in cyclic order.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::WornRobotArmor => Self::OrganicCreatureHide,
            Self::OrganicCreatureHide => Self::TacticalWovenCloth,
            Self::TacticalWovenCloth => Self::WornRobotArmor,
        }
    }

    /// Construct the production [`MaterialStack`] recipe for this preset.
    pub fn build_stack(self) -> MaterialStack {
        match self {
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

    // For Lit mode, render a beveled studio inspection aperture revealing an
    // inner dark anodized metallic core sphere (classic PBR shaderball look).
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
        // Subtle limb darkening so spherical depth stays legible during mask inspection.
        let shade = 0.72 + 0.28 * lz.powf(0.45);
        return (raw * shade).clamp(Vec3::ZERO, Vec3::ONE);
    }

    // Sample PBR material maps and geometry masks.
    let albedo = sample_albedo_linear(ctx.pbr, u, v);
    let (roughness, metallic) = sample_mr(ctx.pbr, u, v);
    let surface = ctx.masks.sample(u, v);
    let feat = eval_shaderball_features(lx, ly, phi);

    // Construct tangent frame (T, B, N) on the sphere + blend baked normal map.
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

    // Beveled lip normal around the circular inspection aperture.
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
    // Inner brushed tungsten-titanium core recessed inside the shaderball shell.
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

    // 3-point studio lighting rig: warm key, cool fill, crisp rim.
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

        // Subtle warm subsurface wrap transmission on thin organic zones.
        if metal < 0.2 && thickness < 0.55 {
            let thin = ((0.55 - thickness) / 0.55).clamp(0.0, 1.0);
            let wrap = (n.dot(l_dir) + 0.45).clamp(0.0, 1.0) * 0.42;
            let back = ((-l_dir).dot(v).max(0.0) + 0.25).clamp(0.0, 1.0);
            let sss = albedo * Vec3::new(1.35, 0.58, 0.34) * thin * (wrap + back * 0.35) * 0.30;
            lo += sss * radiance * (1.0 - metal);
        }
    }

    // Procedural Studio IBL (overhead softbox + cool horizon + dark floor bounce).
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
    // Vertical cyclorama gradient (studio floor -> cool horizon -> softbox zenith).
    let floor = Vec3::new(0.05, 0.06, 0.08);
    let horizon = Vec3::new(0.18, 0.23, 0.31);
    let sky = Vec3::new(0.42, 0.50, 0.64);
    let mut env = if y >= 0.0 {
        horizon.lerp(sky, y.powf(0.65))
    } else {
        horizon.lerp(floor, (-y).powf(0.55))
    };

    // Studio overhead & side softbox reflection panels sharpened at low roughness.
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
    // Radial dark studio cyclorama gradient.
    let rx = sx - cx;
    let ry = sy - (cy - 0.12);
    let radial = (rx * rx + ry * ry).sqrt().clamp(0.0, 1.5);
    let t = (radial / 1.35).clamp(0.0, 1.0);
    let center_col = Vec3::new(0.088, 0.106, 0.145);
    let edge_col = Vec3::new(0.024, 0.029, 0.042);
    let mut bg = center_col.lerp(edge_col, t * t * (3.0 - 2.0 * t));

    // Soft elliptical floor contact shadow beneath the shaderball.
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
            // Cool blue concave (<0.5), neutral slate flat (0.5), warm amber-white convex (>0.5).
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
    // glTF convention: G = roughness, B = metallic.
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
            SmartMask::HeightBand { .. } => {
                self.world_pos = true;
            }
            SmartMask::Invert(inner) => self.collect(inner),
            SmartMask::Multiply(a, b) | SmartMask::Max(a, b) => {
                self.collect(a);
                self.collect(b);
            }
        }
    }
}

impl NodeGraphLayout {
    /// Compile and validate `stack` via [`MaterialStack::compile_to_material_graph`]
    /// and construct a clean, non-overlapping 5-column hierarchical node graph:
    ///
    /// 1. **Geometry Masks** (`Curvature`, `AO`, `WorldNormal`, `WorldPos`, `Thickness`)
    /// 2. **SmartMask Nodes** (one per layer, wired from used geometry sources)
    /// 3. **LayerSurface PBR Nodes** (one per layer with RGB swatch + roughness/metallic/height)
    /// 4. **LayerBlend Cascade** (ordered bottom-to-top compositing chain)
    /// 5. **PBR Output Sink** (`Base Color`, `Metallic`, `Roughness`, `Height`)
    pub fn from_stack(stack: &MaterialStack) -> Result<Self, String> {
        let compiled = stack.compile_to_material_graph()?;
        let compiled_node_count = compiled.node_count();

        let mut nodes = Vec::new();
        let mut wires = Vec::new();

        // Column X positions & fixed card dimensions ensuring wide wire corridors
        // and strict non-overlap.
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
        // Display top layer at the top or bottom-to-top flowing into PBR Output:
        // placing index 0 at the top and cascading downward keeps every blend wire
        // clean, monotonic, and visually free of crossings!
        let mut prev_blend_node: Option<usize> = None;

        for (layer_idx, layer) in stack.layers.iter().enumerate() {
            let y = TOP_Y + layer_idx as f32 * ROW_STEP;
            let active = layer.enabled && layer.opacity > 0.0;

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

            // Column 3: LayerBlend card.
            let blend_rect = Rect {
                x: COL_X[3],
                y,
                w: COL_W[3],
                h: CARD_H,
            };
            let blend_id = nodes.len();
            let pct = (layer.opacity * 100.0).round() as u32;
            let blend_title = if layer_idx == 0 {
                format!("Base · {pct}%")
            } else {
                format!("{} · {pct}%", blend_mode_label(layer.blend_mode))
            };
            let blend_sub = if active {
                format!("L{} Composite", layer_idx + 1)
            } else {
                format!("L{} Bypassed", layer_idx + 1)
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

            // Wire previous blend output -> Base input.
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
            // Wire LayerSurface -> Top input.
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
            // Wire SmartMask -> Mask input.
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

        nodes.push(GraphNodeCard {
            id: out_id,
            category: NodeCategory::PbrOutput,
            title: "PBR OUTPUT".to_string(),
            subtitle: format!(
                "Bump {:.1}x · {} ops",
                stack.bump_strength, compiled_node_count
            ),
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
        min_y = min_y.min(node.rect.y - 26.0); // Room for column header labels.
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
        SmartMask::Multiply(a, b) => format!(
            "Multiply({} × {})",
            smart_mask_tag(a),
            smart_mask_tag(b)
        ),
        SmartMask::Max(a, b) => format!("Max({}, {})", smart_mask_tag(a), smart_mask_tag(b)),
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
