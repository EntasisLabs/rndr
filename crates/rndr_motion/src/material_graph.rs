//! Procedural node-based PBR material graph that bakes into [`BakedPbrMaps`]
//! for direct use with [`crate::PaintCanvas3d`].

use std::fmt;
use std::sync::{Arc, OnceLock};

use rndr_core::Color;
use serde::{Deserialize, Serialize};

use crate::paint3d::PaintCanvas3d;

/// Minimum physically plausible roughness (matches glTF and [`crate::PaintCanvas3d`]).
const MIN_ROUGHNESS: f32 = 0.04;

/// Maximum Perlin fBm octave count evaluated per texel.
const MAX_OCTAVES: u32 = 16;

/// Baked texture resolution for procedural [`MaterialPreset`] surfaces.
const PRESET_BAKE_SIZE: u32 = 128;

/// Opaque handle identifying a node inside a [`MaterialGraph`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MatNodeId(pub usize);

/// Errors returned while validating or baking a [`MaterialGraph`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaterialGraphError {
    /// No output node has been assigned via [`MaterialGraph::set_output`].
    MissingOutput,
    /// A node reference points outside the graph's node table.
    InvalidNode(usize),
    /// A directed dependency cycle was found among reachable nodes.
    CycleDetected,
    /// Requested bake dimensions were zero or overflowed buffer sizing.
    InvalidSize,
}

impl fmt::Display for MaterialGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingOutput => write!(f, "material graph has no output node configured"),
            Self::InvalidNode(id) => write!(f, "material graph references invalid node id {id}"),
            Self::CycleDetected => write!(f, "material graph contains a dependency cycle"),
            Self::InvalidSize => write!(f, "material graph bake dimensions must be non-zero"),
        }
    }
}

impl std::error::Error for MaterialGraphError {}

/// Sampled surface geometry and UV context evaluated per texel during
/// geometry-aware material baking.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceContext {
    /// Surface texture coordinates `(u, v)`.
    pub uv: [f32; 2],
    /// Normalized surface curvature in `[0, 1]` (`0.5` = flat, `> 0.5` = convex,
    /// `< 0.5` = concave).
    pub curvature: f32,
    /// Ambient occlusion visibility in `[0, 1]` (`1.0` = exposed, `0.0` = occluded).
    pub ambient_occlusion: f32,
    /// 3D world-space surface position `(x, y, z)`.
    pub world_position: [f32; 3],
    /// Unit-length 3D world-space surface normal `(nx, ny, nz)`.
    pub world_normal: [f32; 3],
    /// Normalized local surface thickness in `[0, 1]` (`0.0` = thin, `1.0` = thick).
    pub thickness: f32,
    /// Optional baked cavity in `[0, 1]` (`1.0` = deep cavity). `None` means
    /// [`MatNode::CavityMask`] derives cavity from ambient occlusion and curvature.
    pub baked_cavity: Option<f32>,
}

impl SurfaceContext {
    /// Neutral flat-plane surface context at `(u, v)` used when baking without
    /// explicit [`GeometryMasks`].
    #[inline]
    fn flat(u: f32, v: f32) -> Self {
        Self {
            uv: [u, v],
            curvature: 0.5,
            ambient_occlusion: 1.0,
            world_position: [u, 0.0, v],
            world_normal: [0.0, 1.0, 0.0],
            thickness: 1.0,
            baked_cavity: None,
        }
    }
}

/// Pre-baked mesh geometry masks in UV space used by
/// [`MaterialGraph::bake_with_geometry`] to drive curvature wear, cavity grime,
/// subsurface thickness, upward dust, and world-space triplanar projections.
#[derive(Clone, Debug, PartialEq)]
pub struct GeometryMasks {
    /// Mask grid width in texels.
    pub width: u32,
    /// Mask grid height in texels.
    pub height: u32,
    /// Normalized curvature per texel in `[0, 1]` (`0.5` = flat, `> 0.5` = convex
    /// edge/chamfer, `< 0.5` = concave crease/cavity).
    pub curvature: Vec<f32>,
    /// Ambient occlusion per texel in `[0, 1]` (`1.0` = fully exposed,
    /// `0.0` = deep occluded recess).
    pub ambient_occlusion: Vec<f32>,
    /// 3D world-space surface position per texel.
    pub world_position: Vec<[f32; 3]>,
    /// 3D world-space surface normal per texel.
    pub world_normal: Vec<[f32; 3]>,
    /// Normalized local thickness per texel in `[0, 1]` for subsurface
    /// scattering on thin anatomy (ears, wings, fins).
    pub thickness: Vec<f32>,
    /// Optional baked cavity map in `[0, 1]` (`1.0` = deep cavity). Empty means
    /// cavity is derived from [`Self::ambient_occlusion`] and [`Self::curvature`].
    pub cavity: Vec<f32>,
}

impl GeometryMasks {
    /// Constructs a neutral flat-plane geometry mask grid with curvature `0.5`,
    /// ambient occlusion `1.0`, upward normal `[0, 1, 0]`, thickness `1.0`, and
    /// planar world positions `[u, 0, v]`.
    pub fn flat(width: u32, height: u32) -> Self {
        let total = (width as usize).checked_mul(height as usize).unwrap_or(0);
        if total == 0 {
            return Self {
                width: 0,
                height: 0,
                curvature: Vec::new(),
                ambient_occlusion: Vec::new(),
                world_position: Vec::new(),
                world_normal: Vec::new(),
                thickness: Vec::new(),
                cavity: Vec::new(),
            };
        }

        let inv_w = 1.0 / width as f32;
        let inv_h = 1.0 / height as f32;
        let mut world_position = Vec::with_capacity(total);
        for y in 0..height as usize {
            let v = (y as f32 + 0.5) * inv_h;
            for x in 0..width as usize {
                let u = (x as f32 + 0.5) * inv_w;
                world_position.push([u, 0.0, v]);
            }
        }

        Self {
            width,
            height,
            curvature: vec![0.5; total],
            ambient_occlusion: vec![1.0; total],
            world_position,
            world_normal: vec![[0.0, 1.0, 0.0]; total],
            thickness: vec![1.0; total],
            cavity: Vec::new(),
        }
    }

    /// Replaces curvature with a baked map of length `width * height`.
    pub fn overlay_curvature(&mut self, map: &[f32]) -> Result<(), String> {
        overlay_scalar_map(
            &mut self.curvature,
            map,
            self.width,
            self.height,
            "curvature",
        )
    }

    /// Replaces ambient occlusion with a baked map of length `width * height`.
    pub fn overlay_occlusion(&mut self, map: &[f32]) -> Result<(), String> {
        overlay_scalar_map(
            &mut self.ambient_occlusion,
            map,
            self.width,
            self.height,
            "occlusion",
        )
    }

    /// Installs a baked cavity map of length `width * height`.
    ///
    /// [`MatNode::CavityMask`] then reads this map instead of deriving cavity
    /// from ambient occlusion and curvature.
    pub fn overlay_cavity(&mut self, map: &[f32]) -> Result<(), String> {
        overlay_scalar_map(&mut self.cavity, map, self.width, self.height, "cavity")
    }

    /// Replaces thickness with a baked map of length `width * height`.
    pub fn overlay_thickness(&mut self, map: &[f32]) -> Result<(), String> {
        overlay_scalar_map(
            &mut self.thickness,
            map,
            self.width,
            self.height,
            "thickness",
        )
    }

    /// Samples all geometry channels at `(u, v)` using clamped bilinear
    /// interpolation and returns a [`SurfaceContext`] with a unit-length
    /// [`SurfaceContext::world_normal`].
    pub fn sample(&self, u: f32, v: f32) -> SurfaceContext {
        let u_fin = finite_or(u, 0.0);
        let v_fin = finite_or(v, 0.0);
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 {
            return SurfaceContext::flat(u_fin, v_fin);
        }

        let uc = u_fin.clamp(0.0, 1.0);
        let vc = v_fin.clamp(0.0, 1.0);
        let fx = (uc * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let fy = (vc * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);

        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = (fx - x0 as f32).clamp(0.0, 1.0);
        let ty = (fy - y0 as f32).clamp(0.0, 1.0);

        let i00 = y0 * w + x0;
        let i10 = y0 * w + x1;
        let i01 = y1 * w + x0;
        let i11 = y1 * w + x1;

        let w00 = (1.0 - tx) * (1.0 - ty);
        let w10 = tx * (1.0 - ty);
        let w01 = (1.0 - tx) * ty;
        let w11 = tx * ty;

        let bilerp_scalar = |buf: &[f32], default: f32| -> f32 {
            let v00 = buf
                .get(i00)
                .copied()
                .map_or(default, |val| finite_or(val, default));
            let v10 = buf
                .get(i10)
                .copied()
                .map_or(default, |val| finite_or(val, default));
            let v01 = buf
                .get(i01)
                .copied()
                .map_or(default, |val| finite_or(val, default));
            let v11 = buf
                .get(i11)
                .copied()
                .map_or(default, |val| finite_or(val, default));
            v00 * w00 + v10 * w10 + v01 * w01 + v11 * w11
        };

        let bilerp_vec3 = |buf: &[[f32; 3]], default: [f32; 3]| -> [f32; 3] {
            let fetch = |idx: usize| -> [f32; 3] {
                buf.get(idx).copied().map_or(default, |val| {
                    [
                        finite_or(val[0], default[0]),
                        finite_or(val[1], default[1]),
                        finite_or(val[2], default[2]),
                    ]
                })
            };
            let v00 = fetch(i00);
            let v10 = fetch(i10);
            let v01 = fetch(i01);
            let v11 = fetch(i11);
            [
                v00[0] * w00 + v10[0] * w10 + v01[0] * w01 + v11[0] * w11,
                v00[1] * w00 + v10[1] * w10 + v01[1] * w01 + v11[1] * w11,
                v00[2] * w00 + v10[2] * w10 + v01[2] * w01 + v11[2] * w11,
            ]
        };

        let curvature = clamp_finite(bilerp_scalar(&self.curvature, 0.5), 0.0, 1.0, 0.5);
        let ambient_occlusion =
            clamp_finite(bilerp_scalar(&self.ambient_occlusion, 1.0), 0.0, 1.0, 1.0);
        let world_position = bilerp_vec3(&self.world_position, [uc, 0.0, vc]);
        let world_normal = normalize_normal(bilerp_vec3(&self.world_normal, [0.0, 1.0, 0.0]));
        let thickness = clamp_finite(bilerp_scalar(&self.thickness, 1.0), 0.0, 1.0, 1.0);
        let expected = w.saturating_mul(h);
        let baked_cavity = if self.cavity.len() == expected && expected > 0 {
            Some(clamp_finite(
                bilerp_scalar(&self.cavity, 0.0),
                0.0,
                1.0,
                0.0,
            ))
        } else {
            None
        };

        SurfaceContext {
            uv: [u_fin, v_fin],
            curvature,
            ambient_occlusion,
            world_position,
            world_normal,
            thickness,
            baked_cavity,
        }
    }
}

fn overlay_scalar_map(
    dest: &mut Vec<f32>,
    map: &[f32],
    width: u32,
    height: u32,
    label: &str,
) -> Result<(), String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| format!("{label} map dimensions overflowed"))?;
    if expected == 0 {
        return Err(format!("{label} map dimensions must be non-zero"));
    }
    if map.len() != expected {
        return Err(format!(
            "{label} map expected {expected} values for {width}x{height}, got {}",
            map.len()
        ));
    }
    dest.clear();
    dest.extend(map.iter().map(|v| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }));
    Ok(())
}

/// Blending operator used by [`MatNode::LayerBlend`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LayerBlendMode {
    /// Standard alpha/mask interpolation from base toward top.
    #[default]
    Normal,
    /// Multiplies base and top channels together.
    Multiply,
    /// Inverse multiply brightening: `1 - (1 - base) * (1 - top)`.
    Screen,
    /// Combines multiply in shadows and screen in highlights.
    Overlay,
    /// Additive brightening clamped to `[0, 1]`.
    Add,
    /// Per-channel minimum of base and top.
    Darken,
    /// Per-channel maximum of base and top.
    Lighten,
}

/// Single control point along a [`MatNode::ColorRamp`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RampStop {
    /// Normalized position along the ramp (typically in `0.0..=1.0`).
    pub t: f32,
    /// RGBA colour emitted at position `t`.
    pub color: Color,
}

/// Procedural shader node inside a [`MaterialGraph`].
#[derive(Clone, Debug, PartialEq)]
pub enum MatNode {
    /// Surface texture coordinates, returning `(u, v, 0, 1)`.
    Uv,
    /// Scales input UV coordinates (or default surface UV when `input` is `None`).
    TileUv {
        /// Optional UV source node; uses default surface UV when `None`.
        input: Option<MatNodeId>,
        /// Horizontal repeat scale factor.
        scale_u: f32,
        /// Vertical repeat scale factor.
        scale_v: f32,
    },
    /// Uniform scalar value broadcast to `(v, v, v, 1)`.
    Constant(f32),
    /// Uniform RGBA colour constant.
    ColorConst(Color),
    /// Deterministic 2D gradient fractal Brownian motion noise in `[0, 1]`.
    PerlinNoise {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Base spatial frequency.
        scale: f32,
        /// Number of fBm octaves (clamped to `1..=16`).
        octaves: u32,
        /// Deterministic hash seed.
        seed: u32,
    },
    /// Deterministic anisotropic 2D gradient fractal Brownian motion noise in
    /// `[0, 1]` with independent U and V frequencies and seamless tile periods.
    AnisoPerlinNoise {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Base horizontal spatial frequency (tiles seamlessly when an integer `>= 2`).
        scale_u: f32,
        /// Base vertical spatial frequency (tiles seamlessly when an integer `>= 2`).
        scale_v: f32,
        /// Number of fBm octaves (clamped to `1..=16`).
        octaves: u32,
        /// Deterministic hash seed.
        seed: u32,
    },
    /// Deterministic 2D Worley/Voronoi cellular distance field in `[0, 1]`.
    Voronoi {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Number of cellular tiles across unit UV space.
        scale: f32,
        /// Feature-point randomness in `[0, 1]`.
        jitter: f32,
        /// Deterministic hash seed.
        seed: u32,
        /// When `true`, emits `F2 - F1` crack/border distance instead of `F1`.
        edge_distance: bool,
    },
    /// Staggered running-bond brick height mask in `[0, 1]`.
    Brick {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Number of brick rows across unit V.
        rows: f32,
        /// Number of brick columns across unit U.
        cols: f32,
        /// Relative mortar thickness per cell in `[0, 0.49]`.
        mortar: f32,
        /// Smooth edge bevel width in `[0, 0.49]`.
        bevel: f32,
    },
    /// Alternating binary checkerboard pattern in `{0, 1}`.
    Checker {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Number of squares across unit UV space.
        scale: f32,
    },
    /// Linear ramp along U (`vertical = false`) or V (`vertical = true`) in `[0, 1]`.
    Gradient {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Selects the V axis when `true`, otherwise the U axis.
        vertical: bool,
    },
    /// Procedural concentric/turbulent wood ring pattern in `[0, 1]`.
    WoodGrain {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Number of growth rings across the domain.
        rings: f32,
        /// Domain-warp turbulence amplitude.
        turbulence: f32,
        /// Deterministic hash seed.
        seed: u32,
    },
    /// Sampled surface curvature in `[0, 1]`, returning `(c, c, c, 1)`
    /// (`0.5` when baked without [`GeometryMasks`]).
    Curvature,
    /// Extracts a crisp convex chamfer/edge wear mask in `[0, 1]` where
    /// `curvature > threshold`.
    ConvexEdge {
        /// Minimum curvature threshold above which the convex mask activates.
        threshold: f32,
        /// Transition steepness controlling how quickly the mask reaches `1.0`.
        sharpness: f32,
    },
    /// Combines low ambient occlusion `(1 - ao)` and concave curvature
    /// `(0.5 - curvature) * 2` into a crevice grime/rust/dirt mask in `[0, 1]`.
    CavityMask {
        /// Contribution weight for ambient occlusion darkness `(1 - ao)`.
        ao_weight: f32,
        /// Contribution weight for concave curvature `(0.5 - curvature) * 2`.
        curvature_weight: f32,
        /// Symmetric contrast exponent (`1.0` = linear, `> 1.0` = sharper mask).
        contrast: f32,
    },
    /// Sampled ambient occlusion in `[0, 1]`, returning `(ao, ao, ao, 1)`.
    AmbientOcclusion,
    /// Sampled 3D world-space surface position, returning `(x, y, z, 1)`.
    WorldPosition,
    /// Sampled unit-length 3D world-space surface normal, returning `(nx, ny, nz, 1)`.
    WorldNormal,
    /// Top-facing surface mask in `[0, 1]` where `world_normal.y > threshold`,
    /// driving dust, snow, or moss accumulation.
    UpwardMask {
        /// Minimum vertical normal component (`world_normal.y`) to activate.
        threshold: f32,
        /// Transition steepness controlling how quickly the mask reaches `1.0`.
        sharpness: f32,
    },
    /// Sampled local subsurface thickness in `[0, 1]`, returning `(t, t, t, 1)`.
    Thickness,
    /// Seamless 3-axis (XY, XZ, YZ) world-space Perlin fBm blended by
    /// `abs(world_normal)^blend_sharpness`, eliminating UV seams on 3D meshes.
    TriplanarNoise {
        /// Base world-space noise frequency.
        scale: f32,
        /// Normal-weight sharpening exponent for triplanar blending.
        blend_sharpness: f32,
        /// Number of fBm octaves (clamped to `1..=16`).
        octaves: u32,
        /// Deterministic hash seed.
        seed: u32,
    },
    /// World-space vertical streaks and drips. Noise is stretched along `Y`
    /// so runoff follows gravity instead of UV islands.
    WorldStreaks {
        /// Horizontal world-space frequency.
        scale: f32,
        /// Vertical stretch (`> 1` lengthens drips).
        stretch: f32,
        /// Number of fBm octaves (clamped to `1..=16`).
        octaves: u32,
        /// Deterministic hash seed.
        seed: u32,
    },
    /// Linearly remaps RGB channels from `[in_min, in_max]` to
    /// `[out_min, out_max]`, optionally clamping to the target range.
    RemapRange {
        /// Input node to remap.
        input: MatNodeId,
        /// Input range start.
        in_min: f32,
        /// Input range end.
        in_max: f32,
        /// Output range start.
        out_min: f32,
        /// Output range end.
        out_max: f32,
        /// When `true`, clamps the normalized parameter to `[0, 1]`.
        clamp: bool,
    },
    /// Composites `top` over `base` using [`LayerBlendMode`], `mask`, and
    /// global `opacity`.
    LayerBlend {
        /// Underlying base layer node.
        base: MatNodeId,
        /// Foreground layer node blended over `base`.
        top: MatNodeId,
        /// Scalar mask node (red channel in `[0, 1]`) gating the blend.
        mask: MatNodeId,
        /// Global layer opacity multiplier in `[0, 1]`.
        opacity: f32,
        /// Per-channel blend operator.
        mode: LayerBlendMode,
    },
    /// Rotated rectangular stencil decal emitting premultiplied RGBA color
    /// inside its bounds and transparent black outside.
    Decal {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Decal center in UV space `[u, v]`.
        center: [f32; 2],
        /// Full width and height of the decal rectangle `[width, height]`.
        size: [f32; 2],
        /// Counter-clockwise rotation angle in radians around `center`.
        rotation_rad: f32,
        /// RGBA decal colour inside the stencil bounds.
        color: Color,
        /// Edge crispness in `[0, 1]` (`1.0` = hard edge, `0.0` = fully feathered).
        edge_hardness: f32,
    },
    /// Procedural plain-weave warp/weft cloth height and micro-roughness mask
    /// in `[0, 1]`.
    FabricWeave {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Number of warp threads across unit U.
        warp_scale: f32,
        /// Number of weft threads across unit V.
        weft_scale: f32,
        /// Contrast of thread crown relief vs interstitial pores in `[0, 1]`.
        thread_contrast: f32,
    },
    /// Component-wise RGB addition of two node outputs.
    Add(MatNodeId, MatNodeId),
    /// Component-wise RGBA multiplication of two node outputs.
    Multiply(MatNodeId, MatNodeId),
    /// Linearly blends `a` and `b` using the scalar red channel of `factor`.
    Mix {
        /// Value selected when `factor == 0`.
        a: MatNodeId,
        /// Value selected when `factor == 1`.
        b: MatNodeId,
        /// Blend factor node (clamped to `[0, 1]`).
        factor: MatNodeId,
    },
    /// Clamps RGB channels of `input` into `[min, max]`.
    Clamp {
        /// Input node to clamp.
        input: MatNodeId,
        /// Lower clamp bound.
        min: f32,
        /// Upper clamp bound.
        max: f32,
    },
    /// Cubic Hermite smoothstep mapping `[edge0, edge1]` to `[0, 1]`.
    Smoothstep {
        /// Input node to remap.
        input: MatNodeId,
        /// Lower transition threshold.
        edge0: f32,
        /// Upper transition threshold.
        edge1: f32,
    },
    /// Computes `1.0 - x` on each RGB channel of the input node.
    Invert(MatNodeId),
    /// Raises non-negative RGB channels of `input` to `exponent`.
    Power {
        /// Input node.
        input: MatNodeId,
        /// Power exponent.
        exponent: f32,
    },
    /// Maps the scalar red channel of `input` through piecewise-linear colour stops.
    ColorRamp {
        /// Scalar input node.
        input: MatNodeId,
        /// Control points sorted by [`RampStop::t`] during evaluation.
        stops: Vec<RampStop>,
    },
    /// Terminal PBR output node packing albedo, metallic, roughness, and height.
    PbrOutput {
        /// Base albedo RGBA colour node.
        base_color: MatNodeId,
        /// Optional scalar metallic node (`0.0` when `None`).
        metallic: Option<MatNodeId>,
        /// Optional scalar roughness node (`0.5` when `None`).
        roughness: Option<MatNodeId>,
        /// Optional scalar height/bump node (`0.0` when `None`).
        height: Option<MatNodeId>,
        /// Tangent-space normal baking strength used by [`BakedPbrMaps::bake_normal_map`].
        normal_strength: f32,
    },
}

impl MatNode {
    fn collect_inputs(&self, out: &mut Vec<MatNodeId>) {
        out.clear();
        match self {
            Self::Uv
            | Self::Constant(_)
            | Self::ColorConst(_)
            | Self::Curvature
            | Self::ConvexEdge { .. }
            | Self::CavityMask { .. }
            | Self::AmbientOcclusion
            | Self::WorldPosition
            | Self::WorldNormal
            | Self::UpwardMask { .. }
            | Self::Thickness
            | Self::TriplanarNoise { .. }
            | Self::WorldStreaks { .. } => {}
            Self::TileUv { input, .. } => {
                if let Some(id) = *input {
                    out.push(id);
                }
            }
            Self::PerlinNoise { uv, .. }
            | Self::AnisoPerlinNoise { uv, .. }
            | Self::Voronoi { uv, .. }
            | Self::Brick { uv, .. }
            | Self::Checker { uv, .. }
            | Self::Gradient { uv, .. }
            | Self::WoodGrain { uv, .. }
            | Self::Decal { uv, .. }
            | Self::FabricWeave { uv, .. } => {
                if let Some(id) = *uv {
                    out.push(id);
                }
            }
            Self::Add(a, b) | Self::Multiply(a, b) => {
                out.push(*a);
                out.push(*b);
            }
            Self::Mix { a, b, factor } => {
                out.push(*a);
                out.push(*b);
                out.push(*factor);
            }
            Self::LayerBlend {
                base, top, mask, ..
            } => {
                out.push(*base);
                out.push(*top);
                out.push(*mask);
            }
            Self::Clamp { input, .. }
            | Self::Smoothstep { input, .. }
            | Self::Invert(input)
            | Self::Power { input, .. }
            | Self::ColorRamp { input, .. }
            | Self::RemapRange { input, .. } => {
                out.push(*input);
            }
            Self::PbrOutput {
                base_color,
                metallic,
                roughness,
                height,
                ..
            } => {
                out.push(*base_color);
                if let Some(id) = *metallic {
                    out.push(id);
                }
                if let Some(id) = *roughness {
                    out.push(id);
                }
                if let Some(id) = *height {
                    out.push(id);
                }
            }
        }
    }
}

/// CPU-baked multi-channel PBR texture buffers produced by [`MaterialGraph::bake`].
#[derive(Clone, Debug, PartialEq)]
pub struct BakedPbrMaps {
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
    /// RGBA8 albedo pixel buffer of length `width * height * 4`.
    pub albedo_rgba8: Vec<u8>,
    /// RGBA8 metallic-roughness buffer in glTF layout (`[255, rough_u8, metal_u8, 255]`).
    pub metallic_roughness_rgba8: Vec<u8>,
    /// Row-major scalar height/bump field in `[-1.0, 1.0]` of length `width * height`.
    pub height_field: Vec<f32>,
    /// Normal-map baking strength forwarded to [`Self::bake_normal_map`].
    pub normal_strength: f32,
}

impl BakedPbrMaps {
    /// Bakes [`Self::height_field`] into an RGBA8 tangent-space normal map of
    /// length `width * height * 4` using a 3x3 Sobel kernel, matching
    /// [`crate::PaintCanvas3d::bake_normal_map`].
    ///
    /// A flat height field encodes to `[128, 128, 255, 255]`.
    pub fn bake_normal_map(&self) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let Some(total) = w.checked_mul(h) else {
            return Vec::new();
        };
        if total == 0 || self.height_field.len() < total {
            return Vec::new();
        }

        let mut out = vec![0u8; total * 4];
        let strength = if self.normal_strength.is_finite() {
            self.normal_strength.max(0.0)
        } else {
            0.0
        };
        let scale = strength * 0.25;

        for y in 0..h {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            let row_m = ym * w;
            let row_c = y * w;
            let row_p = yp * w;

            for x in 0..w {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);

                let tl = self.height_field[row_m + xm];
                let tc = self.height_field[row_m + x];
                let tr = self.height_field[row_m + xp];
                let ml = self.height_field[row_c + xm];
                let mr = self.height_field[row_c + xp];
                let bl = self.height_field[row_p + xm];
                let bc = self.height_field[row_p + x];
                let br = self.height_field[row_p + xp];

                let dx = (tr + 2.0 * mr + br) - (tl + 2.0 * ml + bl);
                let dy = (bl + 2.0 * bc + br) - (tl + 2.0 * tc + tr);

                let nx = -dx * scale;
                let ny = -dy * scale;
                let nz = 1.0f32;
                let inv_len = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt();

                let idx4 = (row_c + x) * 4;
                out[idx4] = encode_normal_component(nx * inv_len);
                out[idx4 + 1] = encode_normal_component(ny * inv_len);
                out[idx4 + 2] = encode_normal_component(nz * inv_len);
                out[idx4 + 3] = 255;
            }
        }
        out
    }
}

/// Directed acyclic procedural shader graph that bakes into [`BakedPbrMaps`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MaterialGraph {
    nodes: Vec<MatNode>,
    output: Option<MatNodeId>,
}

impl MaterialGraph {
    /// Creates an empty material graph with no nodes and no output set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a node to the graph and returns its [`MatNodeId`].
    pub fn add(&mut self, node: MatNode) -> MatNodeId {
        let id = MatNodeId(self.nodes.len());
        self.nodes.push(node);
        id
    }

    /// Sets the terminal output node evaluated by [`Self::validate`] and [`Self::bake`].
    pub fn set_output(&mut self, output: MatNodeId) {
        self.output = Some(output);
    }

    /// Returns the total number of nodes stored in this graph.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Validates that an output node is configured, all reachable references are
    /// in bounds, and the reachable subgraph is acyclic, returning the
    /// topological evaluation order (dependencies before dependents).
    pub fn validate(&self) -> Result<Vec<usize>, MaterialGraphError> {
        let out_id = self.output.ok_or(MaterialGraphError::MissingOutput)?;
        if out_id.0 >= self.nodes.len() {
            return Err(MaterialGraphError::InvalidNode(out_id.0));
        }

        // 0 = unvisited, 1 = visiting (on active DFS path), 2 = visited.
        let mut state = vec![0u8; self.nodes.len()];
        let mut order = Vec::new();
        let mut stack = vec![(out_id.0, false)];
        let mut deps = Vec::with_capacity(4);

        while let Some((idx, expanded)) = stack.pop() {
            if expanded {
                if state[idx] != 2 {
                    state[idx] = 2;
                    order.push(idx);
                }
                continue;
            }
            match state[idx] {
                2 => continue,
                1 => return Err(MaterialGraphError::CycleDetected),
                _ => {
                    state[idx] = 1;
                    stack.push((idx, true));
                    self.nodes[idx].collect_inputs(&mut deps);
                    for dep in deps.iter().rev().copied() {
                        if dep.0 >= self.nodes.len() {
                            return Err(MaterialGraphError::InvalidNode(dep.0));
                        }
                        match state[dep.0] {
                            1 => return Err(MaterialGraphError::CycleDetected),
                            0 => stack.push((dep.0, false)),
                            _ => {}
                        }
                    }
                }
            }
        }

        Ok(order)
    }

    /// Evaluates the validated graph at every texel center across a
    /// `width` × `height` grid using neutral flat-plane geometry defaults and
    /// encodes the resulting PBR maps.
    pub fn bake(&self, width: u32, height: u32) -> Result<BakedPbrMaps, MaterialGraphError> {
        self.bake_internal(width, height, None)
    }

    /// Evaluates the validated graph at every texel center across a
    /// `width` × `height` grid, sampling curvature, ambient occlusion,
    /// world-space position/normal, and thickness from `masks`.
    pub fn bake_with_geometry(
        &self,
        width: u32,
        height: u32,
        masks: &GeometryMasks,
    ) -> Result<BakedPbrMaps, MaterialGraphError> {
        self.bake_internal(width, height, Some(masks))
    }

    fn bake_internal(
        &self,
        width: u32,
        height: u32,
        masks: Option<&GeometryMasks>,
    ) -> Result<BakedPbrMaps, MaterialGraphError> {
        let Some(total) = (width as usize).checked_mul(height as usize) else {
            return Err(MaterialGraphError::InvalidSize);
        };
        if total == 0 || total.checked_mul(4).is_none() {
            return Err(MaterialGraphError::InvalidSize);
        }

        let order = self.validate()?;
        let out_idx = self.output.ok_or(MaterialGraphError::MissingOutput)?.0;

        // Pre-sort any ColorRamp stops once so the hot texel loop does zero allocations.
        let compiled_ramps: Vec<Option<Vec<RampStop>>> = self
            .nodes
            .iter()
            .map(|node| match node {
                MatNode::ColorRamp { stops, .. } => {
                    let mut sorted = stops.clone();
                    sorted.sort_by(|a, b| {
                        let ta = clamp_finite(a.t, f32::MIN, f32::MAX, 0.0);
                        let tb = clamp_finite(b.t, f32::MIN, f32::MAX, 0.0);
                        ta.total_cmp(&tb)
                    });
                    Some(sorted)
                }
                _ => None,
            })
            .collect();

        let (base_color_idx, metallic_idx, roughness_idx, height_idx, normal_strength) =
            match &self.nodes[out_idx] {
                MatNode::PbrOutput {
                    base_color,
                    metallic,
                    roughness,
                    height,
                    normal_strength,
                } => (
                    base_color.0,
                    metallic.map(|id| id.0),
                    roughness.map(|id| id.0),
                    height.map(|id| id.0),
                    if normal_strength.is_finite() {
                        normal_strength.max(0.0)
                    } else {
                        0.0
                    },
                ),
                _ => (out_idx, None, None, None, 1.0),
            };

        let mut albedo_rgba8 = vec![0u8; total * 4];
        let mut metallic_roughness_rgba8 = vec![0u8; total * 4];
        let mut height_field = vec![0.0f32; total];
        let mut values = vec![[0.0f32; 4]; self.nodes.len()];

        let inv_w = 1.0 / width as f32;
        let inv_h = 1.0 / height as f32;

        for y in 0..height as usize {
            let v = (y as f32 + 0.5) * inv_h;
            let row_offset = y * width as usize;

            for x in 0..width as usize {
                let u = (x as f32 + 0.5) * inv_w;
                let ctx = match masks {
                    Some(m) => m.sample(u, v),
                    None => SurfaceContext::flat(u, v),
                };

                for &node_idx in &order {
                    values[node_idx] = eval_node(
                        &self.nodes[node_idx],
                        compiled_ramps[node_idx].as_deref(),
                        &values,
                        &ctx,
                    );
                }

                let albedo = values[base_color_idx];
                let metallic = metallic_idx.map_or(0.0, |idx| values[idx][0]);
                let roughness = roughness_idx.map_or(0.5, |idx| values[idx][0]);
                let height_val = height_idx.map_or(0.0, |idx| values[idx][0]);

                let idx = row_offset + x;
                let idx4 = idx * 4;

                albedo_rgba8[idx4] = encode_u8(clamp_finite(albedo[0], 0.0, 1.0, 0.0));
                albedo_rgba8[idx4 + 1] = encode_u8(clamp_finite(albedo[1], 0.0, 1.0, 0.0));
                albedo_rgba8[idx4 + 2] = encode_u8(clamp_finite(albedo[2], 0.0, 1.0, 0.0));
                albedo_rgba8[idx4 + 3] = encode_u8(clamp_finite(albedo[3], 0.0, 1.0, 1.0));

                // glTF convention: G = roughness, B = metallic.
                let rough_u8 = encode_u8(clamp_finite(roughness, MIN_ROUGHNESS, 1.0, 0.5));
                let metal_u8 = encode_u8(clamp_finite(metallic, 0.0, 1.0, 0.0));
                metallic_roughness_rgba8[idx4] = 255;
                metallic_roughness_rgba8[idx4 + 1] = rough_u8;
                metallic_roughness_rgba8[idx4 + 2] = metal_u8;
                metallic_roughness_rgba8[idx4 + 3] = 255;

                height_field[idx] = clamp_finite(height_val, -1.0, 1.0, 0.0);
            }
        }

        Ok(BakedPbrMaps {
            width,
            height,
            albedo_rgba8,
            metallic_roughness_rgba8,
            height_field,
            normal_strength,
        })
    }

    /// Procedural terracotta brick wall with recessed grey mortar, rougher
    /// mortar joints, smoother clay bricks, and embossed brick bevel height.
    pub fn brick_wall() -> Self {
        let mut g = Self::new();
        let brick_mask = g.add(MatNode::Brick {
            uv: None,
            rows: 4.0,
            cols: 2.0,
            mortar: 0.14,
            bevel: 0.16,
        });
        let clay_noise = g.add(MatNode::PerlinNoise {
            uv: None,
            scale: 6.0,
            octaves: 3,
            seed: 11,
        });
        let brick_color = g.add(MatNode::ColorRamp {
            input: clay_noise,
            stops: vec![
                RampStop {
                    t: 0.2,
                    color: Color::rgb(0.45, 0.17, 0.11), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.55,
                    color: Color::rgb(0.64, 0.25, 0.15), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.9,
                    color: Color::rgb(0.73, 0.33, 0.21), // design-lint: Procedural material preset.
                },
            ],
        });
        let mortar_color = g.add(MatNode::ColorConst(Color::rgb(0.58, 0.56, 0.53))); // design-lint: Procedural material preset.
        let base_color = g.add(MatNode::Mix {
            a: mortar_color,
            b: brick_color,
            factor: brick_mask,
        });

        let metallic = g.add(MatNode::Constant(0.0));

        let brick_rough_lo = g.add(MatNode::Constant(0.56));
        let brick_rough_hi = g.add(MatNode::Constant(0.68));
        let brick_rough = g.add(MatNode::Mix {
            a: brick_rough_lo,
            b: brick_rough_hi,
            factor: clay_noise,
        });
        let mortar_rough = g.add(MatNode::Constant(0.92));
        let roughness = g.add(MatNode::Mix {
            a: mortar_rough,
            b: brick_rough,
            factor: brick_mask,
        });

        let brick_elevation = g.add(MatNode::Constant(0.85));
        let brick_h = g.add(MatNode::Multiply(brick_mask, brick_elevation));
        let grain_amp = g.add(MatNode::Constant(0.15));
        let grain_h = g.add(MatNode::Multiply(clay_noise, grain_amp));
        let height_sum = g.add(MatNode::Add(brick_h, grain_h));
        let height = g.add(MatNode::Clamp {
            input: height_sum,
            min: 0.0,
            max: 1.0,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 3.0,
        });
        g.set_output(out);
        g
    }

    /// Procedural anisotropic brushed metal with stretched Perlin streaks,
    /// high metallic response (~0.92), and varied low roughness.
    pub fn brushed_metal() -> Self {
        let mut g = Self::new();
        let streaks = g.add(MatNode::AnisoPerlinNoise {
            uv: None,
            scale_u: 4.0,
            scale_v: 56.0,
            octaves: 4,
            seed: 23,
        });
        let base_color = g.add(MatNode::ColorRamp {
            input: streaks,
            stops: vec![
                RampStop {
                    t: 0.15,
                    color: Color::rgb(0.60, 0.63, 0.68), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.55,
                    color: Color::rgb(0.75, 0.78, 0.82), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.9,
                    color: Color::rgb(0.86, 0.88, 0.91), // design-lint: Procedural material preset.
                },
            ],
        });

        let metal_lo = g.add(MatNode::Constant(0.88));
        let metal_hi = g.add(MatNode::Constant(0.96));
        let metallic = g.add(MatNode::Mix {
            a: metal_lo,
            b: metal_hi,
            factor: streaks,
        });

        let rough_lo = g.add(MatNode::Constant(0.18));
        let rough_hi = g.add(MatNode::Constant(0.38));
        let roughness = g.add(MatNode::Mix {
            a: rough_lo,
            b: rough_hi,
            factor: streaks,
        });

        let groove_scale = g.add(MatNode::Constant(0.35));
        let height = g.add(MatNode::Multiply(streaks, groove_scale));

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 1.5,
        });
        g.set_output(out);
        g
    }

    /// Procedural cobblestone pavement with Voronoi `F2 - F1` mortar cracks,
    /// varied granite/slate tones, and pronounced normal relief.
    pub fn cobblestone() -> Self {
        let mut g = Self::new();
        let cracks = g.add(MatNode::Voronoi {
            uv: None,
            scale: 4.0,
            jitter: 0.85,
            seed: 37,
            edge_distance: true,
        });
        let stone_mask = g.add(MatNode::Smoothstep {
            input: cracks,
            edge0: 0.05,
            edge1: 0.18,
        });
        let stone_noise = g.add(MatNode::PerlinNoise {
            uv: None,
            scale: 5.0,
            octaves: 4,
            seed: 41,
        });
        let stone_color = g.add(MatNode::ColorRamp {
            input: stone_noise,
            stops: vec![
                RampStop {
                    t: 0.2,
                    color: Color::rgb(0.28, 0.29, 0.31), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.55,
                    color: Color::rgb(0.46, 0.44, 0.40), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.85,
                    color: Color::rgb(0.59, 0.56, 0.51), // design-lint: Procedural material preset.
                },
            ],
        });
        let mortar_color = g.add(MatNode::ColorConst(Color::rgb(0.16, 0.14, 0.12))); // design-lint: Procedural material preset.
        let base_color = g.add(MatNode::Mix {
            a: mortar_color,
            b: stone_color,
            factor: stone_mask,
        });

        let metallic = g.add(MatNode::Constant(0.02));

        let stone_rough_lo = g.add(MatNode::Constant(0.55));
        let stone_rough_hi = g.add(MatNode::Constant(0.76));
        let stone_rough = g.add(MatNode::Mix {
            a: stone_rough_lo,
            b: stone_rough_hi,
            factor: stone_noise,
        });
        let mortar_rough = g.add(MatNode::Constant(0.95));
        let roughness = g.add(MatNode::Mix {
            a: mortar_rough,
            b: stone_rough,
            factor: stone_mask,
        });

        let dome_amp = g.add(MatNode::Constant(0.45));
        let dome = g.add(MatNode::Multiply(cracks, dome_amp));
        let base_step_amp = g.add(MatNode::Constant(0.4));
        let base_step = g.add(MatNode::Multiply(stone_mask, base_step_amp));
        let relief = g.add(MatNode::Add(base_step, dome));
        let grit_amp = g.add(MatNode::Constant(0.15));
        let grit = g.add(MatNode::Multiply(stone_noise, grit_amp));
        let height_sum = g.add(MatNode::Add(relief, grit));
        let height = g.add(MatNode::Clamp {
            input: height_sum,
            min: 0.0,
            max: 1.0,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 4.0,
        });
        g.set_output(out);
        g
    }

    /// Procedural warm timber planks with turbulent wood grain rings, plank
    /// seams, a warm walnut-to-pine colour ramp, and grain-modulated roughness.
    pub fn wood_planks() -> Self {
        let mut g = Self::new();
        let grain = g.add(MatNode::WoodGrain {
            uv: None,
            rings: 8.0,
            turbulence: 0.35,
            seed: 53,
        });
        let fiber = g.add(MatNode::AnisoPerlinNoise {
            uv: None,
            scale_u: 8.0,
            scale_v: 40.0,
            octaves: 3,
            seed: 59,
        });
        let fiber_blend = g.add(MatNode::Constant(0.2));
        let wood_pattern = g.add(MatNode::Mix {
            a: grain,
            b: fiber,
            factor: fiber_blend,
        });
        let wood_color = g.add(MatNode::ColorRamp {
            input: wood_pattern,
            stops: vec![
                RampStop {
                    t: 0.0,
                    color: Color::rgb(0.26, 0.14, 0.07), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.45,
                    color: Color::rgb(0.52, 0.31, 0.16), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.8,
                    color: Color::rgb(0.68, 0.46, 0.25), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 1.0,
                    color: Color::rgb(0.76, 0.56, 0.34), // design-lint: Procedural material preset.
                },
            ],
        });
        let plank_mask = g.add(MatNode::Brick {
            uv: None,
            rows: 4.0,
            cols: 1.0,
            mortar: 0.05,
            bevel: 0.06,
        });
        let seam_color = g.add(MatNode::ColorConst(Color::rgb(0.14, 0.08, 0.04))); // design-lint: Procedural material preset.
        let base_color = g.add(MatNode::Mix {
            a: seam_color,
            b: wood_color,
            factor: plank_mask,
        });

        let metallic = g.add(MatNode::Constant(0.0));

        let latewood_rough = g.add(MatNode::Constant(0.38));
        let earlywood_rough = g.add(MatNode::Constant(0.68));
        let grain_rough = g.add(MatNode::Mix {
            a: latewood_rough,
            b: earlywood_rough,
            factor: wood_pattern,
        });
        let seam_rough = g.add(MatNode::Constant(0.88));
        let roughness = g.add(MatNode::Mix {
            a: seam_rough,
            b: grain_rough,
            factor: plank_mask,
        });

        let plank_h_scale = g.add(MatNode::Constant(0.75));
        let plank_h = g.add(MatNode::Multiply(plank_mask, plank_h_scale));
        let grain_h_scale = g.add(MatNode::Constant(0.25));
        let grain_h = g.add(MatNode::Multiply(wood_pattern, grain_h_scale));
        let height_sum = g.add(MatNode::Add(plank_h, grain_h));
        let height = g.add(MatNode::Clamp {
            input: height_sum,
            min: 0.0,
            max: 1.0,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 2.0,
        });
        g.set_output(out);
        g
    }

    /// Procedural weathered iron blending shiny dark metal (`metallic ~ 0.95`)
    /// with matte orange iron oxide rust (`metallic ~ 0.05`).
    pub fn rusted_iron() -> Self {
        let mut g = Self::new();
        let corrosion_noise = g.add(MatNode::PerlinNoise {
            uv: None,
            scale: 4.0,
            octaves: 4,
            seed: 71,
        });
        let rust_mask = g.add(MatNode::Smoothstep {
            input: corrosion_noise,
            edge0: 0.42,
            edge1: 0.60,
        });
        let detail_noise = g.add(MatNode::PerlinNoise {
            uv: None,
            scale: 8.0,
            octaves: 3,
            seed: 79,
        });

        let iron_color = g.add(MatNode::ColorRamp {
            input: detail_noise,
            stops: vec![
                RampStop {
                    t: 0.2,
                    color: Color::rgb(0.20, 0.21, 0.24), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.8,
                    color: Color::rgb(0.32, 0.34, 0.38), // design-lint: Procedural material preset.
                },
            ],
        });
        let rust_color = g.add(MatNode::ColorRamp {
            input: detail_noise,
            stops: vec![
                RampStop {
                    t: 0.15,
                    color: Color::rgb(0.38, 0.14, 0.06), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.55,
                    color: Color::rgb(0.58, 0.22, 0.08), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.9,
                    color: Color::rgb(0.71, 0.30, 0.10), // design-lint: Procedural material preset.
                },
            ],
        });
        let base_color = g.add(MatNode::Mix {
            a: iron_color,
            b: rust_color,
            factor: rust_mask,
        });

        let iron_metal = g.add(MatNode::Constant(0.95));
        let rust_metal = g.add(MatNode::Constant(0.05));
        let metallic = g.add(MatNode::Mix {
            a: iron_metal,
            b: rust_metal,
            factor: rust_mask,
        });

        let iron_rough = g.add(MatNode::Constant(0.22));
        let rust_rough = g.add(MatNode::Constant(0.90));
        let roughness = g.add(MatNode::Mix {
            a: iron_rough,
            b: rust_rough,
            factor: rust_mask,
        });

        let iron_height = g.add(MatNode::Constant(0.55));
        let pit_scale = g.add(MatNode::Constant(0.5));
        let rust_pits = g.add(MatNode::Multiply(detail_noise, pit_scale));
        let height = g.add(MatNode::Mix {
            a: iron_height,
            b: rust_pits,
            factor: rust_mask,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 2.5,
        });
        g.set_output(out);
        g
    }

    /// Geometry-aware painted metal preset that chips paint along convex
    /// chamfers ([`MatNode::ConvexEdge`] + triplanar wear noise) to expose
    /// shiny metallic steel, while accumulating rough matte grime inside
    /// occluded concave recesses ([`MatNode::CavityMask`]).
    pub fn painted_worn_metal(paint: Color, bare_metal: Color, grime: Color) -> Self {
        let mut g = Self::new();

        let convex = g.add(MatNode::ConvexEdge {
            threshold: 0.58,
            sharpness: 4.0,
        });
        let scratch_noise = g.add(MatNode::TriplanarNoise {
            scale: 8.0,
            blend_sharpness: 4.0,
            octaves: 4,
            seed: 101,
        });
        let scratch_mod = g.add(MatNode::RemapRange {
            input: scratch_noise,
            in_min: 0.0,
            in_max: 1.0,
            out_min: 0.55,
            out_max: 1.0,
            clamp: true,
        });
        let edge_wear = g.add(MatNode::Multiply(convex, scratch_mod));

        let cavity = g.add(MatNode::CavityMask {
            ao_weight: 0.65,
            curvature_weight: 0.35,
            contrast: 1.4,
        });
        let grime_noise = g.add(MatNode::TriplanarNoise {
            scale: 6.0,
            blend_sharpness: 4.0,
            octaves: 3,
            seed: 107,
        });
        let grime_mod = g.add(MatNode::RemapRange {
            input: grime_noise,
            in_min: 0.0,
            in_max: 1.0,
            out_min: 0.70,
            out_max: 1.0,
            clamp: true,
        });
        let grime_mask = g.add(MatNode::Multiply(cavity, grime_mod));

        let micro = g.add(MatNode::PerlinNoise {
            uv: None,
            scale: 5.0,
            octaves: 3,
            seed: 113,
        });
        let paint_var = g.add(MatNode::RemapRange {
            input: micro,
            in_min: 0.0,
            in_max: 1.0,
            out_min: 0.92,
            out_max: 1.04,
            clamp: true,
        });
        let paint_col = g.add(MatNode::ColorConst(paint));
        let varied_paint = g.add(MatNode::Multiply(paint_col, paint_var));
        let metal_col = g.add(MatNode::ColorConst(bare_metal));
        let grime_col = g.add(MatNode::ColorConst(grime));

        let with_wear = g.add(MatNode::LayerBlend {
            base: varied_paint,
            top: metal_col,
            mask: edge_wear,
            opacity: 1.0,
            mode: LayerBlendMode::Normal,
        });
        let base_color = g.add(MatNode::LayerBlend {
            base: with_wear,
            top: grime_col,
            mask: grime_mask,
            opacity: 0.92,
            mode: LayerBlendMode::Normal,
        });

        let paint_metal = g.add(MatNode::Constant(0.08));
        let bare_metal_m = g.add(MatNode::Constant(0.94));
        let wear_metal = g.add(MatNode::Mix {
            a: paint_metal,
            b: bare_metal_m,
            factor: edge_wear,
        });
        let grime_metal = g.add(MatNode::Constant(0.02));
        let metallic = g.add(MatNode::Mix {
            a: wear_metal,
            b: grime_metal,
            factor: grime_mask,
        });

        let paint_rough_lo = g.add(MatNode::Constant(0.42));
        let paint_rough_hi = g.add(MatNode::Constant(0.52));
        let paint_rough = g.add(MatNode::Mix {
            a: paint_rough_lo,
            b: paint_rough_hi,
            factor: micro,
        });
        let bare_rough = g.add(MatNode::Constant(0.18));
        let wear_rough = g.add(MatNode::Mix {
            a: paint_rough,
            b: bare_rough,
            factor: edge_wear,
        });
        let grime_rough = g.add(MatNode::Constant(0.92));
        let roughness = g.add(MatNode::Mix {
            a: wear_rough,
            b: grime_rough,
            factor: grime_mask,
        });

        let paint_h = g.add(MatNode::Constant(0.65));
        let scratch_h = g.add(MatNode::Constant(0.30));
        let wear_h = g.add(MatNode::Mix {
            a: paint_h,
            b: scratch_h,
            factor: edge_wear,
        });
        let grit_amp = g.add(MatNode::Constant(0.15));
        let grit_h = g.add(MatNode::Multiply(grime_noise, grit_amp));
        let micro_amp = g.add(MatNode::Constant(0.10));
        let micro_h = g.add(MatNode::Multiply(micro, micro_amp));
        let h_partial = g.add(MatNode::Add(wear_h, grit_h));
        let h_sum = g.add(MatNode::Add(h_partial, micro_h));
        let height = g.add(MatNode::Clamp {
            input: h_sum,
            min: 0.0,
            max: 1.0,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 2.0,
        });
        g.set_output(out);
        g
    }

    /// Geometry-aware organic creature skin preset combining seamless
    /// world-space pores ([`MatNode::TriplanarNoise`]), deep crevice darkening
    /// ([`MatNode::CavityMask`]), and subsurface warmth on thin regions such as
    /// ears, wings, and fins ([`MatNode::Thickness`]).
    pub fn organic_creature_skin(base_skin: Color, cavity_tint: Color, sss_tint: Color) -> Self {
        let mut g = Self::new();

        let pores = g.add(MatNode::TriplanarNoise {
            scale: 18.0,
            blend_sharpness: 4.0,
            octaves: 4,
            seed: 211,
        });
        let mottle = g.add(MatNode::TriplanarNoise {
            scale: 5.0,
            blend_sharpness: 3.0,
            octaves: 3,
            seed: 223,
        });
        let mottle_scale = g.add(MatNode::RemapRange {
            input: mottle,
            in_min: 0.0,
            in_max: 1.0,
            out_min: 0.90,
            out_max: 1.08,
            clamp: true,
        });

        let skin_col = g.add(MatNode::ColorConst(base_skin));
        let mottled_skin = g.add(MatNode::Multiply(skin_col, mottle_scale));

        let cavity = g.add(MatNode::CavityMask {
            ao_weight: 0.65,
            curvature_weight: 0.35,
            contrast: 1.5,
        });
        let cavity_col = g.add(MatNode::ColorConst(cavity_tint));
        let skin_with_cavities = g.add(MatNode::LayerBlend {
            base: mottled_skin,
            top: cavity_col,
            mask: cavity,
            opacity: 0.85,
            mode: LayerBlendMode::Normal,
        });

        let thickness = g.add(MatNode::Thickness);
        let thin_mask = g.add(MatNode::RemapRange {
            input: thickness,
            in_min: 0.0,
            in_max: 0.85,
            out_min: 1.0,
            out_max: 0.0,
            clamp: true,
        });
        let sss_col = g.add(MatNode::ColorConst(sss_tint));
        let base_color = g.add(MatNode::LayerBlend {
            base: skin_with_cavities,
            top: sss_col,
            mask: thin_mask,
            opacity: 0.75,
            mode: LayerBlendMode::Normal,
        });

        let metallic = g.add(MatNode::Constant(0.0));

        let skin_rough_lo = g.add(MatNode::Constant(0.36));
        let skin_rough_hi = g.add(MatNode::Constant(0.56));
        let pore_rough = g.add(MatNode::Mix {
            a: skin_rough_lo,
            b: skin_rough_hi,
            factor: pores,
        });
        let cavity_rough = g.add(MatNode::Constant(0.82));
        let roughness = g.add(MatNode::Mix {
            a: pore_rough,
            b: cavity_rough,
            factor: cavity,
        });

        let pore_amp = g.add(MatNode::Constant(0.55));
        let pore_h = g.add(MatNode::Multiply(pores, pore_amp));
        let mottle_amp = g.add(MatNode::Constant(0.45));
        let mottle_h = g.add(MatNode::Multiply(mottle, mottle_amp));
        let h_sum = g.add(MatNode::Add(pore_h, mottle_h));
        let height = g.add(MatNode::Clamp {
            input: h_sum,
            min: 0.0,
            max: 1.0,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 1.8,
        });
        g.set_output(out);
        g
    }
}

/// Procedural PBR material presets selectable on scene objects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MaterialPreset {
    /// No procedural material overlay; keeps the bare surface colour.
    #[default]
    None,
    /// Terracotta brick wall with recessed grey mortar.
    BrickWall,
    /// Anisotropic brushed metal with fine specular streaks.
    BrushedMetal,
    /// Cobblestone pavement with Voronoi mortar relief.
    Cobblestone,
    /// Warm timber planks with turbulent wood grain.
    WoodPlanks,
    /// Weathered iron blending bare metal with matte oxide rust.
    RustedIron,
}

impl MaterialPreset {
    /// All selectable material presets in cycling order.
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::BrickWall,
        Self::BrushedMetal,
        Self::Cobblestone,
        Self::WoodPlanks,
        Self::RustedIron,
    ];

    /// Returns `true` when no procedural material preset is active.
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }

    /// Short display label for UI controls.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "Bare",
            Self::BrickWall => "Brick",
            Self::BrushedMetal => "Metal",
            Self::Cobblestone => "Stone",
            Self::WoodPlanks => "Wood",
            Self::RustedIron => "Rust",
        }
    }

    /// Cycles to the next preset in [`Self::ALL`], wrapping back to [`Self::None`].
    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|&preset| preset == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    /// Returns the procedural [`MaterialGraph`] for this preset, or `None` for [`Self::None`].
    pub fn graph(self) -> Option<MaterialGraph> {
        match self {
            Self::None => None,
            Self::BrickWall => Some(MaterialGraph::brick_wall()),
            Self::BrushedMetal => Some(MaterialGraph::brushed_metal()),
            Self::Cobblestone => Some(MaterialGraph::cobblestone()),
            Self::WoodPlanks => Some(MaterialGraph::wood_planks()),
            Self::RustedIron => Some(MaterialGraph::rusted_iron()),
        }
    }

    /// Returns the cached `128×128` procedural PBR [`PaintCanvas3d`] surface for
    /// this preset, lazily baking it once on first use.
    ///
    /// Returns `None` for [`Self::None`].
    pub fn surface(self) -> Option<Arc<PaintCanvas3d>> {
        static BRICK_WALL: OnceLock<Arc<PaintCanvas3d>> = OnceLock::new();
        static BRUSHED_METAL: OnceLock<Arc<PaintCanvas3d>> = OnceLock::new();
        static COBBLESTONE: OnceLock<Arc<PaintCanvas3d>> = OnceLock::new();
        static WOOD_PLANKS: OnceLock<Arc<PaintCanvas3d>> = OnceLock::new();
        static RUSTED_IRON: OnceLock<Arc<PaintCanvas3d>> = OnceLock::new();

        let slot = match self {
            Self::None => return None,
            Self::BrickWall => &BRICK_WALL,
            Self::BrushedMetal => &BRUSHED_METAL,
            Self::Cobblestone => &COBBLESTONE,
            Self::WoodPlanks => &WOOD_PLANKS,
            Self::RustedIron => &RUSTED_IRON,
        };
        let surface = slot.get_or_init(|| {
            let baked = self
                .graph()
                .expect("non-None material preset always has a graph")
                .bake(PRESET_BAKE_SIZE, PRESET_BAKE_SIZE)
                .expect("built-in material preset graph must bake cleanly");
            Arc::new(PaintCanvas3d::from_baked(&baked))
        });
        Some(Arc::clone(surface))
    }
}

fn eval_node(
    node: &MatNode,
    sorted_stops: Option<&[RampStop]>,
    values: &[[f32; 4]],
    ctx: &SurfaceContext,
) -> [f32; 4] {
    let default_u = ctx.uv[0];
    let default_v = ctx.uv[1];
    match node {
        MatNode::Uv => [default_u, default_v, 0.0, 1.0],
        MatNode::TileUv {
            input,
            scale_u,
            scale_v,
        } => {
            let (u, v) = resolve_uv(*input, values, default_u, default_v);
            let su = finite_or(*scale_u, 1.0);
            let sv = finite_or(*scale_v, 1.0);
            [u * su, v * sv, 0.0, 1.0]
        }
        MatNode::Constant(c) => {
            let v = finite_or(*c, 0.0);
            [v, v, v, 1.0]
        }
        MatNode::ColorConst(c) => [
            finite_or(c.r, 0.0),
            finite_or(c.g, 0.0),
            finite_or(c.b, 0.0),
            clamp_finite(c.a, 0.0, 1.0, 1.0),
        ],
        MatNode::PerlinNoise {
            uv,
            scale,
            octaves,
            seed,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let n = perlin_fbm(u, v, *scale, *octaves, *seed);
            [n, n, n, 1.0]
        }
        MatNode::AnisoPerlinNoise {
            uv,
            scale_u,
            scale_v,
            octaves,
            seed,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let n = perlin_fbm_aniso(u, v, *scale_u, *scale_v, *octaves, *seed);
            [n, n, n, 1.0]
        }
        MatNode::Voronoi {
            uv,
            scale,
            jitter,
            seed,
            edge_distance,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let d = voronoi_2d(u, v, *scale, *jitter, *seed, *edge_distance);
            [d, d, d, 1.0]
        }
        MatNode::Brick {
            uv,
            rows,
            cols,
            mortar,
            bevel,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let m = brick_mask(u, v, *rows, *cols, *mortar, *bevel);
            [m, m, m, 1.0]
        }
        MatNode::Checker { uv, scale } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let s = finite_or(*scale, 1.0).max(1e-4);
            let ix = finite_or(u * s, 0.0).floor() as i64;
            let iy = finite_or(v * s, 0.0).floor() as i64;
            let c = if ix.wrapping_add(iy).rem_euclid(2) == 0 {
                1.0
            } else {
                0.0
            };
            [c, c, c, 1.0]
        }
        MatNode::Gradient { uv, vertical } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let raw = if *vertical { v } else { u };
            let g = if (0.0..=1.0).contains(&raw) {
                raw
            } else {
                raw.rem_euclid(1.0)
            };
            [g, g, g, 1.0]
        }
        MatNode::WoodGrain {
            uv,
            rings,
            turbulence,
            seed,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let w = wood_grain(u, v, *rings, *turbulence, *seed);
            [w, w, w, 1.0]
        }
        MatNode::Curvature => {
            let c = clamp_finite(ctx.curvature, 0.0, 1.0, 0.5);
            [c, c, c, 1.0]
        }
        MatNode::ConvexEdge {
            threshold,
            sharpness,
        } => {
            let c = clamp_finite(ctx.curvature, 0.0, 1.0, 0.5);
            let m = threshold_ramp(c, *threshold, *sharpness, 0.0, 1.0, 0.55);
            [m, m, m, 1.0]
        }
        MatNode::CavityMask {
            ao_weight,
            curvature_weight,
            contrast,
        } => {
            let m = if let Some(baked) = ctx.baked_cavity {
                eval_cavity_mask(1.0 - baked, 0.5, 1.0, 0.0, *contrast)
            } else {
                eval_cavity_mask(
                    ctx.ambient_occlusion,
                    ctx.curvature,
                    *ao_weight,
                    *curvature_weight,
                    *contrast,
                )
            };
            [m, m, m, 1.0]
        }
        MatNode::AmbientOcclusion => {
            let ao = clamp_finite(ctx.ambient_occlusion, 0.0, 1.0, 1.0);
            [ao, ao, ao, 1.0]
        }
        MatNode::WorldPosition => [
            finite_or(ctx.world_position[0], 0.0),
            finite_or(ctx.world_position[1], 0.0),
            finite_or(ctx.world_position[2], 0.0),
            1.0,
        ],
        MatNode::WorldNormal => {
            let n = normalize_normal(ctx.world_normal);
            [n[0], n[1], n[2], 1.0]
        }
        MatNode::UpwardMask {
            threshold,
            sharpness,
        } => {
            let n = normalize_normal(ctx.world_normal);
            let m = threshold_ramp(n[1], *threshold, *sharpness, -1.0, 1.0, 0.5);
            [m, m, m, 1.0]
        }
        MatNode::Thickness => {
            let t = clamp_finite(ctx.thickness, 0.0, 1.0, 1.0);
            [t, t, t, 1.0]
        }
        MatNode::TriplanarNoise {
            scale,
            blend_sharpness,
            octaves,
            seed,
        } => {
            let n = triplanar_noise(
                ctx.world_position,
                ctx.world_normal,
                *scale,
                *blend_sharpness,
                *octaves,
                *seed,
            );
            [n, n, n, 1.0]
        }
        MatNode::WorldStreaks {
            scale,
            stretch,
            octaves,
            seed,
        } => {
            let n = world_streaks(ctx.world_position, *scale, *stretch, *octaves, *seed);
            [n, n, n, 1.0]
        }
        MatNode::RemapRange {
            input,
            in_min,
            in_max,
            out_min,
            out_max,
            clamp,
        } => {
            let v = values[input.0];
            let in_lo = finite_or(*in_min, 0.0);
            let in_hi = finite_or(*in_max, 1.0);
            let out_lo = finite_or(*out_min, 0.0);
            let out_hi = finite_or(*out_max, 1.0);
            let span = in_hi - in_lo;
            let remap = |x: f32| -> f32 {
                let x = finite_or(x, in_lo);
                let mut t = if span.abs() <= f32::EPSILON {
                    if x < in_lo {
                        0.0
                    } else {
                        1.0
                    }
                } else {
                    (x - in_lo) / span
                };
                if *clamp {
                    t = t.clamp(0.0, 1.0);
                }
                out_lo + (out_hi - out_lo) * t
            };
            [
                remap(v[0]),
                remap(v[1]),
                remap(v[2]),
                clamp_finite(v[3], 0.0, 1.0, 1.0),
            ]
        }
        MatNode::LayerBlend {
            base,
            top,
            mask,
            opacity,
            mode,
        } => eval_layer_blend(
            values[base.0],
            values[top.0],
            values[mask.0][0],
            *opacity,
            *mode,
        ),
        MatNode::Decal {
            uv,
            center,
            size,
            rotation_rad,
            color,
            edge_hardness,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            eval_decal(u, v, *center, *size, *rotation_rad, *color, *edge_hardness)
        }
        MatNode::FabricWeave {
            uv,
            warp_scale,
            weft_scale,
            thread_contrast,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let h = fabric_weave(u, v, *warp_scale, *weft_scale, *thread_contrast);
            [h, h, h, 1.0]
        }
        MatNode::Add(a, b) => {
            let va = values[a.0];
            let vb = values[b.0];
            [
                va[0] + vb[0],
                va[1] + vb[1],
                va[2] + vb[2],
                va[3].max(vb[3]).clamp(0.0, 1.0),
            ]
        }
        MatNode::Multiply(a, b) => {
            let va = values[a.0];
            let vb = values[b.0];
            [
                va[0] * vb[0],
                va[1] * vb[1],
                va[2] * vb[2],
                (va[3] * vb[3]).clamp(0.0, 1.0),
            ]
        }
        MatNode::Mix { a, b, factor } => {
            let va = values[a.0];
            let vb = values[b.0];
            let t = clamp_finite(values[factor.0][0], 0.0, 1.0, 0.0);
            [
                va[0] + (vb[0] - va[0]) * t,
                va[1] + (vb[1] - va[1]) * t,
                va[2] + (vb[2] - va[2]) * t,
                va[3] + (vb[3] - va[3]) * t,
            ]
        }
        MatNode::Clamp { input, min, max } => {
            let v = values[input.0];
            let a = finite_or(*min, 0.0);
            let b = finite_or(*max, 1.0);
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            [
                clamp_finite(v[0], lo, hi, lo),
                clamp_finite(v[1], lo, hi, lo),
                clamp_finite(v[2], lo, hi, lo),
                clamp_finite(v[3], 0.0, 1.0, 1.0),
            ]
        }
        MatNode::Smoothstep {
            input,
            edge0,
            edge1,
        } => {
            let v = values[input.0];
            let e0 = finite_or(*edge0, 0.0);
            let e1 = finite_or(*edge1, 1.0);
            [
                smoothstep(e0, e1, v[0]),
                smoothstep(e0, e1, v[1]),
                smoothstep(e0, e1, v[2]),
                clamp_finite(v[3], 0.0, 1.0, 1.0),
            ]
        }
        MatNode::Invert(input) => {
            let v = values[input.0];
            [1.0 - v[0], 1.0 - v[1], 1.0 - v[2], v[3]]
        }
        MatNode::Power { input, exponent } => {
            let v = values[input.0];
            let exp = finite_or(*exponent, 1.0);
            [
                safe_pow(v[0], exp),
                safe_pow(v[1], exp),
                safe_pow(v[2], exp),
                clamp_finite(v[3], 0.0, 1.0, 1.0),
            ]
        }
        MatNode::ColorRamp { input, stops } => {
            let t = finite_or(values[input.0][0], 0.0);
            let slice = sorted_stops.unwrap_or(stops.as_slice());
            eval_color_ramp(t, slice)
        }
        MatNode::PbrOutput { base_color, .. } => values[base_color.0],
    }
}

#[inline]
fn normalize_normal(n: [f32; 3]) -> [f32; 3] {
    let nx = finite_or(n[0], 0.0);
    let ny = finite_or(n[1], 1.0);
    let nz = finite_or(n[2], 0.0);
    let len_sq = nx * nx + ny * ny + nz * nz;
    if len_sq.is_finite() && len_sq > 1e-12 {
        let inv = 1.0 / len_sq.sqrt();
        [nx * inv, ny * inv, nz * inv]
    } else {
        [0.0, 1.0, 0.0]
    }
}

#[inline]
fn threshold_ramp(
    value: f32,
    threshold: f32,
    sharpness: f32,
    min_thresh: f32,
    max_thresh: f32,
    default_thresh: f32,
) -> f32 {
    let thresh = clamp_finite(threshold, min_thresh, max_thresh, default_thresh);
    if value <= thresh {
        return 0.0;
    }
    let sharp = finite_or(sharpness, 4.0).max(1e-4);
    let band = (max_thresh - thresh).max(1e-4) / sharp;
    smoothstep(thresh, thresh + band, value)
}

fn eval_cavity_mask(
    ambient_occlusion: f32,
    curvature: f32,
    ao_weight: f32,
    curvature_weight: f32,
    contrast: f32,
) -> f32 {
    let ao = clamp_finite(ambient_occlusion, 0.0, 1.0, 1.0);
    let curv = clamp_finite(curvature, 0.0, 1.0, 0.5);
    let ao_term = (1.0 - ao).clamp(0.0, 1.0);
    let concave_term = ((0.5 - curv) * 2.0).clamp(0.0, 1.0);

    let aw = finite_or(ao_weight, 1.0).max(0.0);
    let cw = finite_or(curvature_weight, 1.0).max(0.0);
    let w_sum = aw + cw;
    if w_sum <= 1e-6 {
        return 0.0;
    }

    let raw = if w_sum > 1.0 {
        (aw * ao_term + cw * concave_term) / w_sum
    } else {
        aw * ao_term + cw * concave_term
    }
    .clamp(0.0, 1.0);

    let c = finite_or(contrast, 1.0).max(1e-3);
    if raw <= 0.0 {
        0.0
    } else if raw >= 1.0 {
        1.0
    } else if raw < 0.5 {
        0.5 * safe_pow(2.0 * raw, c)
    } else {
        1.0 - 0.5 * safe_pow(2.0 * (1.0 - raw), c)
    }
    .clamp(0.0, 1.0)
}

fn perlin_fbm_aperiodic(x: f32, y: f32, scale: f32, octaves: u32, seed: u32) -> f32 {
    let base_scale = finite_or(scale, 1.0).max(1e-4);
    let oct_count = octaves.clamp(1, MAX_OCTAVES);

    let mut sum = 0.0f32;
    let mut amp = 1.0f32;
    let mut amp_sum = 0.0f32;
    let mut freq = base_scale;

    for oct in 0..oct_count {
        let oct_seed = seed.wrapping_add(oct.wrapping_mul(0x9e37_79b9));
        let n = perlin_2d(x * freq, y * freq, 0, 0, oct_seed);
        sum += n * amp;
        amp_sum += amp;
        amp *= 0.5;
        freq *= 2.0;
    }

    let normalized = if amp_sum > 0.0 { sum / amp_sum } else { 0.0 };
    (normalized * 0.78 + 0.5).clamp(0.0, 1.0)
}

fn world_streaks(world_pos: [f32; 3], scale: f32, stretch: f32, octaves: u32, seed: u32) -> f32 {
    let px = finite_or(world_pos[0], 0.0);
    let py = finite_or(world_pos[1], 0.0);
    let pz = finite_or(world_pos[2], 0.0);
    let horiz = finite_or(scale, 8.0).max(1e-4);
    let stretch = finite_or(stretch, 4.0).max(1.0);
    let vertical = (horiz / stretch).max(1e-4);
    let a = perlin_fbm_aperiodic(px * horiz, py * vertical, 1.0, octaves, seed);
    let b = perlin_fbm_aperiodic(
        pz * horiz,
        py * vertical,
        1.0,
        octaves,
        seed.wrapping_add(0x9e37_79b9),
    );
    ((a + b) * 0.5).clamp(0.0, 1.0)
}

fn triplanar_noise(
    world_pos: [f32; 3],
    world_normal: [f32; 3],
    scale: f32,
    blend_sharpness: f32,
    octaves: u32,
    seed: u32,
) -> f32 {
    let px = finite_or(world_pos[0], 0.0);
    let py = finite_or(world_pos[1], 0.0);
    let pz = finite_or(world_pos[2], 0.0);
    let n = normalize_normal(world_normal);
    let k = finite_or(blend_sharpness, 4.0).max(0.01);

    let mut wx = safe_pow(n[0].abs(), k);
    let mut wy = safe_pow(n[1].abs(), k);
    let mut wz = safe_pow(n[2].abs(), k);
    let w_sum = wx + wy + wz;
    if w_sum.is_finite() && w_sum > 1e-6 {
        let inv = 1.0 / w_sum;
        wx *= inv;
        wy *= inv;
        wz *= inv;
    } else {
        wx = 0.0;
        wy = 1.0;
        wz = 0.0;
    }

    let n_yz = if wx > 1e-6 {
        perlin_fbm_aperiodic(py, pz, scale, octaves, seed)
    } else {
        0.0
    };
    let n_xz = if wy > 1e-6 {
        perlin_fbm_aperiodic(px, pz, scale, octaves, seed.wrapping_add(0x517c_c1b7))
    } else {
        0.0
    };
    let n_xy = if wz > 1e-6 {
        perlin_fbm_aperiodic(px, py, scale, octaves, seed.wrapping_add(0xa2f9_836e))
    } else {
        0.0
    };

    (n_yz * wx + n_xz * wy + n_xy * wz).clamp(0.0, 1.0)
}

fn eval_layer_blend(
    base: [f32; 4],
    top: [f32; 4],
    mask: f32,
    opacity: f32,
    mode: LayerBlendMode,
) -> [f32; 4] {
    let m = clamp_finite(mask, 0.0, 1.0, 0.0);
    let op = clamp_finite(opacity, 0.0, 1.0, 1.0);
    let top_a = clamp_finite(top[3], 0.0, 1.0, 1.0);
    let base_a = clamp_finite(base[3], 0.0, 1.0, 1.0);
    let factor = (m * op * top_a).clamp(0.0, 1.0);

    let blend_channel = |b_raw: f32, t_raw: f32| -> f32 {
        let b = finite_or(b_raw, 0.0);
        let t = finite_or(t_raw, 0.0);
        let mixed = match mode {
            LayerBlendMode::Normal => t,
            LayerBlendMode::Multiply => b * t,
            LayerBlendMode::Screen => 1.0 - (1.0 - b.clamp(0.0, 1.0)) * (1.0 - t.clamp(0.0, 1.0)),
            LayerBlendMode::Overlay => {
                let bc = b.clamp(0.0, 1.0);
                let tc = t.clamp(0.0, 1.0);
                if bc < 0.5 {
                    2.0 * bc * tc
                } else {
                    1.0 - 2.0 * (1.0 - bc) * (1.0 - tc)
                }
            }
            LayerBlendMode::Add => (b + t).clamp(0.0, 1.0),
            LayerBlendMode::Darken => b.min(t),
            LayerBlendMode::Lighten => b.max(t),
        };
        b + (mixed - b) * factor
    };

    [
        blend_channel(base[0], top[0]),
        blend_channel(base[1], top[1]),
        blend_channel(base[2], top[2]),
        (base_a + (1.0 - base_a) * factor).clamp(0.0, 1.0),
    ]
}

fn eval_decal(
    u: f32,
    v: f32,
    center: [f32; 2],
    size: [f32; 2],
    rotation_rad: f32,
    color: Color,
    edge_hardness: f32,
) -> [f32; 4] {
    let sx = finite_or(size[0], 0.0).abs();
    let sy = finite_or(size[1], 0.0).abs();
    if sx <= 1e-6 || sy <= 1e-6 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    let du = finite_or(u, 0.0) - finite_or(center[0], 0.5);
    let dv = finite_or(v, 0.0) - finite_or(center[1], 0.5);
    let (sin_a, cos_a) = finite_or(rotation_rad, 0.0).sin_cos();
    let lx = du * cos_a + dv * sin_a;
    let ly = -du * sin_a + dv * cos_a;

    let d = (lx.abs() / (sx * 0.5)).max(ly.abs() / (sy * 0.5));
    let hardness = clamp_finite(edge_hardness, 0.0, 1.0, 0.9);
    let mask = if 1.0 - hardness <= 1e-6 {
        if d <= 1.0 {
            1.0
        } else {
            0.0
        }
    } else {
        (1.0 - smoothstep(hardness, 1.0, d)).clamp(0.0, 1.0)
    };

    let r = finite_or(color.r, 0.0);
    let g = finite_or(color.g, 0.0);
    let b = finite_or(color.b, 0.0);
    let a = clamp_finite(color.a, 0.0, 1.0, 1.0);
    [r * mask, g * mask, b * mask, a * mask]
}

fn fabric_weave(u: f32, v: f32, warp_scale: f32, weft_scale: f32, thread_contrast: f32) -> f32 {
    let ws = finite_or(warp_scale, 24.0).max(1e-4);
    let fs = finite_or(weft_scale, 24.0).max(1e-4);
    let contrast = clamp_finite(thread_contrast, 0.0, 1.0, 0.7);

    let su = finite_or(u * ws, 0.0);
    let sv = finite_or(v * fs, 0.0);
    let cell_u = su.floor() as i64;
    let cell_v = sv.floor() as i64;
    let fu = su.rem_euclid(1.0);
    let fv = sv.rem_euclid(1.0);

    let warp_on_top = cell_u.wrapping_add(cell_v).rem_euclid(2) == 0;
    let sin_u = (fu * std::f32::consts::PI).sin();
    let sin_v = (fv * std::f32::consts::PI).sin();

    let warp_arch = if warp_on_top {
        0.65 + 0.35 * sin_v
    } else {
        0.25 + 0.20 * (1.0 - sin_v)
    };
    let weft_arch = if !warp_on_top {
        0.65 + 0.35 * sin_u
    } else {
        0.25 + 0.20 * (1.0 - sin_u)
    };

    let raw = (sin_u * warp_arch).max(sin_v * weft_arch).clamp(0.0, 1.0);
    (0.5 + (raw - 0.5) * contrast).clamp(0.0, 1.0)
}

#[inline]
fn resolve_uv(
    input: Option<MatNodeId>,
    values: &[[f32; 4]],
    default_u: f32,
    default_v: f32,
) -> (f32, f32) {
    match input {
        Some(id) => (
            finite_or(values[id.0][0], default_u),
            finite_or(values[id.0][1], default_v),
        ),
        None => (default_u, default_v),
    }
}

fn eval_color_ramp(t: f32, stops: &[RampStop]) -> [f32; 4] {
    if stops.is_empty() {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let first = stops[0];
    if stops.len() == 1 || t <= first.t {
        return [first.color.r, first.color.g, first.color.b, first.color.a];
    }
    let last = stops[stops.len() - 1];
    if t >= last.t {
        return [last.color.r, last.color.g, last.color.b, last.color.a];
    }
    for pair in stops.windows(2) {
        let s0 = pair[0];
        let s1 = pair[1];
        if t <= s1.t {
            let span = s1.t - s0.t;
            let f = if span.abs() <= f32::EPSILON {
                0.0
            } else {
                ((t - s0.t) / span).clamp(0.0, 1.0)
            };
            return [
                s0.color.r + (s1.color.r - s0.color.r) * f,
                s0.color.g + (s1.color.g - s0.color.g) * f,
                s0.color.b + (s1.color.b - s0.color.b) * f,
                s0.color.a + (s1.color.a - s0.color.a) * f,
            ];
        }
    }
    [last.color.r, last.color.g, last.color.b, last.color.a]
}

#[inline]
fn tile_period(scale: f32) -> i32 {
    if scale >= 2.0 && scale <= (1i32 << 30) as f32 && (scale - scale.round()).abs() < 1e-4 {
        scale.round() as i32
    } else {
        0
    }
}

fn perlin_fbm(u: f32, v: f32, scale: f32, octaves: u32, seed: u32) -> f32 {
    perlin_fbm_aniso(u, v, scale, scale, octaves, seed)
}

fn perlin_fbm_aniso(u: f32, v: f32, scale_u: f32, scale_v: f32, octaves: u32, seed: u32) -> f32 {
    let base_scale_u = finite_or(scale_u, 1.0).max(1e-4);
    let base_scale_v = finite_or(scale_v, 1.0).max(1e-4);
    let oct_count = octaves.clamp(1, MAX_OCTAVES);
    let mut period_u = tile_period(base_scale_u);
    let mut period_v = tile_period(base_scale_v);

    let mut sum = 0.0f32;
    let mut amp = 1.0f32;
    let mut amp_sum = 0.0f32;
    let mut freq_u = base_scale_u;
    let mut freq_v = base_scale_v;

    for oct in 0..oct_count {
        let oct_seed = seed.wrapping_add(oct.wrapping_mul(0x9e37_79b9));
        let n = perlin_2d(u * freq_u, v * freq_v, period_u, period_v, oct_seed);
        sum += n * amp;
        amp_sum += amp;
        amp *= 0.5;
        freq_u *= 2.0;
        freq_v *= 2.0;
        period_u = if period_u > 0 {
            period_u.checked_mul(2).unwrap_or(0)
        } else {
            0
        };
        period_v = if period_v > 0 {
            period_v.checked_mul(2).unwrap_or(0)
        } else {
            0
        };
    }

    let normalized = if amp_sum > 0.0 { sum / amp_sum } else { 0.0 };
    // Theoretical 2D unit-gradient Perlin range is [-sqrt(2)/2, sqrt(2)/2].
    (normalized * 0.78 + 0.5).clamp(0.0, 1.0)
}

fn perlin_2d(x: f32, y: f32, period_x: i32, period_y: i32, seed: u32) -> f32 {
    let mut x = finite_or(x, 0.0);
    let mut y = finite_or(y, 0.0);

    if period_x > 0 {
        x = x.rem_euclid(period_x as f32);
    }
    if period_y > 0 {
        y = y.rem_euclid(period_y as f32);
    }

    let x_floor = x.floor();
    let y_floor = y.floor();
    let x0 = x_floor as i32;
    let y0 = y_floor as i32;
    let fx = (x - x_floor).clamp(0.0, 1.0);
    let fy = (y - y_floor).clamp(0.0, 1.0);

    let ux = fade(fx);
    let uy = fade(fy);

    let (ix0, ix1) = if period_x > 0 {
        let i0 = x0.rem_euclid(period_x);
        let i1 = if i0 == period_x - 1 { 0 } else { i0 + 1 };
        (i0, i1)
    } else {
        (x0, x0.wrapping_add(1))
    };

    let (iy0, iy1) = if period_y > 0 {
        let i0 = y0.rem_euclid(period_y);
        let i1 = if i0 == period_y - 1 { 0 } else { i0 + 1 };
        (i0, i1)
    } else {
        (y0, y0.wrapping_add(1))
    };

    let n00 = grad_dot(ix0, iy0, fx, fy, seed);
    let n10 = grad_dot(ix1, iy0, fx - 1.0, fy, seed);
    let n01 = grad_dot(ix0, iy1, fx, fy - 1.0, seed);
    let n11 = grad_dot(ix1, iy1, fx - 1.0, fy - 1.0, seed);

    let nx0 = n00 + (n10 - n00) * ux;
    let nx1 = n01 + (n11 - n01) * ux;
    nx0 + (nx1 - nx0) * uy
}

#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn grad_dot(ix: i32, iy: i32, dx: f32, dy: f32, seed: u32) -> f32 {
    // 16 evenly spaced unit gradients around the circle for isotropic Perlin noise.
    const GRADS: [(f32, f32); 16] = [
        (1.0, 0.0),
        (0.923_879_5, 0.382_683_43),
        (0.707_106_77, 0.707_106_77),
        (0.382_683_43, 0.923_879_5),
        (0.0, 1.0),
        (-0.382_683_43, 0.923_879_5),
        (-0.707_106_77, 0.707_106_77),
        (-0.923_879_5, 0.382_683_43),
        (-1.0, 0.0),
        (-0.923_879_5, -0.382_683_43),
        (-0.707_106_77, -0.707_106_77),
        (-0.382_683_43, -0.923_879_5),
        (0.0, -1.0),
        (0.382_683_43, -0.923_879_5),
        (0.707_106_77, -0.707_106_77),
        (0.923_879_5, -0.382_683_43),
    ];
    let idx = (hash_2d(ix, iy, seed) & 15) as usize;
    let (gx, gy) = GRADS[idx];
    gx * dx + gy * dy
}

fn voronoi_2d(u: f32, v: f32, scale: f32, jitter: f32, seed: u32, edge_distance: bool) -> f32 {
    let s = finite_or(scale, 1.0).max(1e-4);
    let jit = clamp_finite(jitter, 0.0, 1.0, 1.0);
    let period = tile_period(s);

    let mut px = finite_or(u * s, 0.0);
    let mut py = finite_or(v * s, 0.0);
    if period > 0 {
        let pf = period as f32;
        px = px.rem_euclid(pf);
        py = py.rem_euclid(pf);
    }

    let px_floor = px.floor();
    let py_floor = py.floor();
    let cx = px_floor as i32;
    let cy = py_floor as i32;
    let fx = (px - px_floor).clamp(0.0, 1.0);
    let fy = (py - py_floor).clamp(0.0, 1.0);

    let mut f1 = f32::MAX;
    let mut f2 = f32::MAX;

    for oy in -1..=1 {
        for ox in -1..=1 {
            let nx = cx.wrapping_add(ox);
            let ny = cy.wrapping_add(oy);
            let (hx, hy) = if period > 0 {
                (nx.rem_euclid(period), ny.rem_euclid(period))
            } else {
                (nx, ny)
            };
            let h1 = hash_2d(hx, hy, seed);
            let h2 = hash_2d(hx, hy, seed.wrapping_add(0x6c8e_9cf5));
            let rx = 0.5 + (hash_to_unit_f32(h1) - 0.5) * jit;
            let ry = 0.5 + (hash_to_unit_f32(h2) - 0.5) * jit;

            let dx = (ox as f32 + rx) - fx;
            let dy = (oy as f32 + ry) - fy;
            let dist = (dx * dx + dy * dy).sqrt();

            if dist < f1 {
                f2 = f1;
                f1 = dist;
            } else if dist < f2 {
                f2 = dist;
            }
        }
    }

    if edge_distance {
        (f2 - f1).clamp(0.0, 1.0)
    } else {
        f1.clamp(0.0, 1.0)
    }
}

fn brick_mask(u: f32, v: f32, rows: f32, cols: f32, mortar: f32, bevel: f32) -> f32 {
    let r = finite_or(rows, 4.0).max(1e-4);
    let c = finite_or(cols, 2.0).max(1e-4);
    let m = clamp_finite(mortar, 0.0, 0.49, 0.05);
    let bev = clamp_finite(bevel, 0.0, 0.49, 0.05);

    let vr = finite_or(v * r, 0.0);
    let uc = finite_or(u * c, 0.0);
    let row_idx = vr.floor() as i64;
    let stagger = if row_idx.rem_euclid(2) != 0 { 0.5 } else { 0.0 };

    let bu = (uc + stagger).rem_euclid(1.0);
    let bv = vr.rem_euclid(1.0);

    let du = bu.min(1.0 - bu);
    let dv = bv.min(1.0 - bv);

    let aspect = c / r;
    let hm_v = m * 0.5;
    let hm_u = (hm_v * aspect).min(0.45);
    let bev_v = bev.min((0.5 - hm_v).max(0.0));
    let bev_u = (bev * aspect).min((0.5 - hm_u).max(0.0));

    let mask_u = smoothstep(hm_u, hm_u + bev_u, du);
    let mask_v = smoothstep(hm_v, hm_v + bev_v, dv);
    (mask_u * mask_v).clamp(0.0, 1.0)
}

fn wood_grain(u: f32, v: f32, rings: f32, turbulence: f32, seed: u32) -> f32 {
    let ring_freq = finite_or(rings, 8.0).max(1e-4);
    let turb = finite_or(turbulence, 0.25).max(0.0);

    let warp = perlin_fbm(u * 1.5, v * 0.75, 4.0, 4, seed);
    let cu = (u - 0.5) * 2.0;
    let cv = (v - 0.5) * 0.35;
    let radial = (cu * cu + cv * cv).sqrt();
    let phase = (radial + (warp - 0.5) * turb) * ring_freq * std::f32::consts::TAU;
    let ring = 0.5 + 0.5 * phase.sin();
    clamp_finite(ring, 0.0, 1.0, 0.5)
}

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

#[inline]
fn hash_2d(ix: i32, iy: i32, seed: u32) -> u32 {
    let ux = ix as u32;
    let uy = iy as u32;
    let mixed = ux
        .wrapping_mul(0x9e37_79b1)
        .wrapping_add(uy.wrapping_mul(0x85eb_ca77))
        .wrapping_add(seed.wrapping_mul(0xc2b2_ae3d));
    hash_u32(hash_u32(mixed) ^ ux.rotate_left(13) ^ uy.rotate_right(7))
}

#[inline]
fn hash_to_unit_f32(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let x = finite_or(x, edge0);
    let span = edge1 - edge0;
    if span.abs() <= f32::EPSILON {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn safe_pow(base: f32, exp: f32) -> f32 {
    let b = finite_or(base, 0.0).max(0.0);
    let p = b.powf(exp);
    if p.is_finite() {
        p
    } else {
        0.0
    }
}

#[inline]
fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

#[inline]
fn clamp_finite(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

#[inline]
fn encode_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn encode_normal_component(v: f32) -> u8 {
    ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_output_and_invalid_node_errors() {
        let empty = MaterialGraph::new();
        assert_eq!(empty.validate(), Err(MaterialGraphError::MissingOutput));
        assert_eq!(empty.bake(8, 8), Err(MaterialGraphError::MissingOutput));

        let mut bad_out = MaterialGraph::new();
        bad_out.set_output(MatNodeId(42));
        assert_eq!(bad_out.validate(), Err(MaterialGraphError::InvalidNode(42)));

        let mut bad_ref = MaterialGraph::new();
        let inv = bad_ref.add(MatNode::Invert(MatNodeId(99)));
        let out = bad_ref.add(MatNode::PbrOutput {
            base_color: inv,
            metallic: None,
            roughness: None,
            height: None,
            normal_strength: 1.0,
        });
        bad_ref.set_output(out);
        assert_eq!(bad_ref.validate(), Err(MaterialGraphError::InvalidNode(99)));
        assert_eq!(bad_ref.bake(8, 8), Err(MaterialGraphError::InvalidNode(99)));

        let valid = MaterialGraph::brick_wall();
        assert_eq!(valid.bake(0, 16), Err(MaterialGraphError::InvalidSize));
        assert_eq!(valid.bake(16, 0), Err(MaterialGraphError::InvalidSize));
    }

    #[test]
    fn cycle_detection_catches_direct_and_indirect_cycles() {
        // Direct self-cycle: node 0 -> node 0.
        let mut self_cycle = MaterialGraph::new();
        let n0 = self_cycle.add(MatNode::Invert(MatNodeId(0)));
        let out = self_cycle.add(MatNode::PbrOutput {
            base_color: n0,
            metallic: None,
            roughness: None,
            height: None,
            normal_strength: 1.0,
        });
        self_cycle.set_output(out);
        assert_eq!(
            self_cycle.validate(),
            Err(MaterialGraphError::CycleDetected)
        );
        assert_eq!(
            self_cycle.bake(8, 8),
            Err(MaterialGraphError::CycleDetected)
        );

        // Indirect 2-node cycle: node 0 -> node 1 -> node 0.
        let mut indirect = MaterialGraph::new();
        let a = indirect.add(MatNode::Invert(MatNodeId(1)));
        let b = indirect.add(MatNode::Add(a, a));
        let out2 = indirect.add(MatNode::PbrOutput {
            base_color: b,
            metallic: None,
            roughness: None,
            height: None,
            normal_strength: 1.0,
        });
        indirect.set_output(out2);
        assert_eq!(indirect.validate(), Err(MaterialGraphError::CycleDetected));
    }

    #[test]
    fn diamond_dag_validates_in_topological_order() {
        let mut g = MaterialGraph::new();
        let uv = g.add(MatNode::Uv);
        let noise = g.add(MatNode::PerlinNoise {
            uv: Some(uv),
            scale: 4.0,
            octaves: 2,
            seed: 7,
        });
        let left = g.add(MatNode::Invert(noise));
        let right = g.add(MatNode::Power {
            input: noise,
            exponent: 2.0,
        });
        let merged = g.add(MatNode::Add(left, right));
        let out = g.add(MatNode::PbrOutput {
            base_color: merged,
            metallic: None,
            roughness: None,
            height: Some(merged),
            normal_strength: 1.0,
        });
        g.set_output(out);

        let order = g.validate().expect("diamond DAG must be valid");
        assert_eq!(order.len(), g.node_count());
        let pos = |id: MatNodeId| order.iter().position(|&n| n == id.0).unwrap();
        assert!(pos(uv) < pos(noise));
        assert!(pos(noise) < pos(left));
        assert!(pos(noise) < pos(right));
        assert!(pos(left) < pos(merged));
        assert!(pos(right) < pos(merged));
        assert!(pos(merged) < pos(out));
    }

    #[test]
    fn deterministic_baking_produces_bit_exact_buffers() {
        let graph = MaterialGraph::cobblestone();
        let first = graph.bake(32, 32).expect("first bake");
        let second = graph.bake(32, 32).expect("second bake");

        assert_eq!(first.width, second.width);
        assert_eq!(first.height, second.height);
        assert_eq!(first.albedo_rgba8, second.albedo_rgba8);
        assert_eq!(
            first.metallic_roughness_rgba8,
            second.metallic_roughness_rgba8
        );
        assert_eq!(first.height_field, second.height_field);
        assert_eq!(first.bake_normal_map(), second.bake_normal_map());
    }

    #[test]
    fn brick_wall_separates_mortar_from_brick_and_bakes_bevel_normals() {
        let graph = MaterialGraph::brick_wall();
        let baked = graph.bake(32, 32).expect("brick wall bake");

        // At 32x32 with rows=4, y=0 (v=0.5/32) lies in a horizontal mortar joint,
        // while y=3, x=8 lies squarely inside a terracotta brick face.
        let mortar_idx = 8; // (x=8, y=0)
        let brick_idx = 3 * 32 + 8; // (x=8, y=3)

        let mortar_albedo = &baked.albedo_rgba8[mortar_idx * 4..mortar_idx * 4 + 4];
        let brick_albedo = &baked.albedo_rgba8[brick_idx * 4..brick_idx * 4 + 4];
        // Terracotta bricks are noticeably redder than neutral grey mortar.
        assert!(
            brick_albedo[0] > brick_albedo[2] + 30,
            "expected warm terracotta brick, got {brick_albedo:?}"
        );
        assert!(
            (mortar_albedo[0] as i32 - mortar_albedo[2] as i32).abs() < 20,
            "expected neutral grey mortar, got {mortar_albedo:?}"
        );
        assert_ne!(mortar_albedo, brick_albedo);

        // Mortar roughness (G channel) is much rougher than brick interior.
        let mortar_rough = baked.metallic_roughness_rgba8[mortar_idx * 4 + 1];
        let brick_rough = baked.metallic_roughness_rgba8[brick_idx * 4 + 1];
        assert!(
            mortar_rough > brick_rough + 40,
            "expected rougher mortar ({mortar_rough}) than brick ({brick_rough})"
        );

        // Brick face sits higher than recessed mortar joint.
        let mortar_h = baked.height_field[mortar_idx];
        let brick_h = baked.height_field[brick_idx];
        assert!(
            brick_h > mortar_h + 0.5,
            "expected raised brick ({brick_h}) over mortar ({mortar_h})"
        );

        // Normal map must have non-flat tangent gradients along brick bevels.
        let normals = baked.bake_normal_map();
        assert_eq!(normals.len(), 32 * 32 * 4);
        let non_flat_count = normals
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| (px[0] as i32 - 128).abs() > 10 || (px[1] as i32 - 128).abs() > 10)
            .count();
        assert!(
            non_flat_count > 64,
            "expected strong bevel normal gradients, found only {non_flat_count} non-flat texels"
        );
    }

    #[test]
    fn rusted_iron_produces_both_high_metallic_iron_and_low_metallic_rust() {
        let graph = MaterialGraph::rusted_iron();
        let baked = graph.bake(32, 32).expect("rusted iron bake");

        // glTF convention: B channel (offset 2) encodes metallic.
        let high_metal_count = baked
            .metallic_roughness_rgba8
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[2] > 180)
            .count();
        let low_metal_count = baked
            .metallic_roughness_rgba8
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[2] < 80)
            .count();

        assert!(
            high_metal_count > 32,
            "expected shiny iron patches with B > 180, found {high_metal_count}"
        );
        assert!(
            low_metal_count > 32,
            "expected matte rust patches with B < 80, found {low_metal_count}"
        );
    }

    #[test]
    fn all_five_presets_validate_and_bake_non_constant_finite_maps() {
        let presets: [(&str, MaterialGraph); 5] = [
            ("brick_wall", MaterialGraph::brick_wall()),
            ("brushed_metal", MaterialGraph::brushed_metal()),
            ("cobblestone", MaterialGraph::cobblestone()),
            ("wood_planks", MaterialGraph::wood_planks()),
            ("rusted_iron", MaterialGraph::rusted_iron()),
        ];

        for (name, graph) in presets {
            let order = graph
                .validate()
                .unwrap_or_else(|e| panic!("{name} failed validate: {e}"));
            assert!(!order.is_empty(), "{name} order should be non-empty");

            let baked = graph
                .bake(32, 32)
                .unwrap_or_else(|e| panic!("{name} failed bake: {e}"));
            assert_eq!(baked.width, 32, "{name}");
            assert_eq!(baked.height, 32, "{name}");
            assert_eq!(baked.albedo_rgba8.len(), 32 * 32 * 4, "{name}");
            assert_eq!(baked.metallic_roughness_rgba8.len(), 32 * 32 * 4, "{name}");
            assert_eq!(baked.height_field.len(), 32 * 32, "{name}");

            assert!(
                baked
                    .height_field
                    .iter()
                    .all(|h| h.is_finite() && (-1.0..=1.0).contains(h)),
                "{name} height field must be finite and within [-1, 1]"
            );

            // Albedo must not be flat/constant.
            let first_albedo: [u8; 4] = baked.albedo_rgba8[0..4].try_into().unwrap();
            assert!(
                baked
                    .albedo_rgba8
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|&px| px != first_albedo),
                "{name} albedo should vary across texels"
            );

            // Roughness (G channel) must not be flat/constant.
            let first_rough = baked.metallic_roughness_rgba8[1];
            assert!(
                baked
                    .metallic_roughness_rgba8
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|px| px[1] != first_rough),
                "{name} roughness should vary across texels"
            );

            // Height field must have non-zero variance.
            let min_h = baked
                .height_field
                .iter()
                .copied()
                .fold(f32::INFINITY, f32::min);
            let max_h = baked
                .height_field
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                max_h - min_h > 0.05,
                "{name} height field should vary (min={min_h}, max={max_h})"
            );

            // Normal map must be properly sized and non-flat.
            let normals = baked.bake_normal_map();
            assert_eq!(normals.len(), 32 * 32 * 4, "{name}");
            assert!(
                normals
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|px| px[0] != 128 || px[1] != 128),
                "{name} normal map should contain surface relief"
            );
        }
    }

    #[test]
    fn checker_gradient_voronoi_f1_ramp_sorting_and_flat_normal_map() {
        // Checker + Invert + Clamp + Power + Gradient + unsorted ColorRamp.
        let mut g = MaterialGraph::new();
        let uv = g.add(MatNode::Uv);
        let tiled = g.add(MatNode::TileUv {
            input: Some(uv),
            scale_u: 2.0,
            scale_v: 2.0,
        });
        let checker = g.add(MatNode::Checker {
            uv: Some(tiled),
            scale: 2.0,
        });
        let grad = g.add(MatNode::Gradient {
            uv: None,
            vertical: true,
        });
        let vor_f1 = g.add(MatNode::Voronoi {
            uv: None,
            scale: 3.0,
            jitter: 0.7,
            seed: 5,
            edge_distance: false,
        });
        let inv = g.add(MatNode::Invert(checker));
        let powered = g.add(MatNode::Power {
            input: grad,
            exponent: 2.0,
        });
        let clamped = g.add(MatNode::Clamp {
            input: vor_f1,
            min: 0.1,
            max: 0.9,
        });
        // Intentionally unsorted stops to verify pre-sorting.
        let ramp = g.add(MatNode::ColorRamp {
            input: powered,
            stops: vec![
                RampStop {
                    t: 1.0,
                    color: Color::WHITE,
                },
                RampStop {
                    t: 0.0,
                    color: Color::BLACK,
                },
            ],
        });
        let flat_h = g.add(MatNode::Constant(0.0));
        let out = g.add(MatNode::PbrOutput {
            base_color: ramp,
            metallic: Some(inv),
            roughness: Some(clamped),
            height: Some(flat_h),
            normal_strength: 2.0,
        });
        g.set_output(out);

        let baked = g.bake(16, 16).expect("bake custom graph");
        // Top row has small v -> dark albedo; bottom row has large v -> bright albedo.
        assert!(baked.albedo_rgba8[0] < 16);
        assert!(baked.albedo_rgba8[(15 * 16) * 4] > 220);

        // Flat height field encodes every texel normal to [128, 128, 255, 255].
        let normals = baked.bake_normal_map();
        assert!(normals
            .as_chunks::<4>()
            .0
            .iter()
            .all(|&px| px == [128, 128, 255, 255]));

        // Error Display formatting is non-empty for all variants.
        for err in [
            MaterialGraphError::MissingOutput,
            MaterialGraphError::InvalidNode(7),
            MaterialGraphError::CycleDetected,
            MaterialGraphError::InvalidSize,
        ] {
            assert!(!err.to_string().is_empty());
        }
    }

    #[test]
    fn brushed_metal_does_not_repeat_bands_and_tiles_seamlessly() {
        let w = 64usize;
        let h = 224usize;
        let baked = MaterialGraph::brushed_metal()
            .bake(w as u32, h as u32)
            .expect("brushed metal bake");
        let normals = baked.bake_normal_map();

        // Previously TileUv(1, 14) + PerlinNoise(scale=4) repeated identically
        // every 1/14th of V (every 16 rows at height 224).
        let mut max_albedo_diff = 0u8;
        let mut max_rough_diff = 0u8;
        let mut max_normal_diff = 0u8;
        for y in 0..(h - 16) {
            for x in 0..w {
                let i0 = (y * w + x) * 4;
                let i1 = ((y + 16) * w + x) * 4;
                for c in 0..3 {
                    max_albedo_diff = max_albedo_diff
                        .max(baked.albedo_rgba8[i0 + c].abs_diff(baked.albedo_rgba8[i1 + c]));
                }
                max_rough_diff = max_rough_diff.max(
                    baked.metallic_roughness_rgba8[i0 + 1]
                        .abs_diff(baked.metallic_roughness_rgba8[i1 + 1]),
                );
                for c in 0..2 {
                    max_normal_diff =
                        max_normal_diff.max(normals[i0 + c].abs_diff(normals[i1 + c]));
                }
            }
        }
        assert!(
            max_albedo_diff > 15,
            "brushed_metal albedo must not repeat in 14 identical bands (max_diff={max_albedo_diff})"
        );
        assert!(
            max_rough_diff > 15,
            "brushed_metal roughness must not repeat in 14 identical bands (max_diff={max_rough_diff})"
        );
        assert!(
            max_normal_diff > 15,
            "brushed_metal normals must not repeat in 14 identical bands (max_diff={max_normal_diff})"
        );

        // Verify exact mathematical periodicity across U=0..1 and V=0..1.
        for yi in 0..8 {
            for xi in 0..8 {
                let u = (xi as f32 + 0.37) / 8.0;
                let v = (yi as f32 + 0.61) / 8.0;
                let base = perlin_fbm_aniso(u, v, 4.0, 56.0, 4, 23);
                let wrap_u = perlin_fbm_aniso(u + 1.0, v, 4.0, 56.0, 4, 23);
                let wrap_v = perlin_fbm_aniso(u, v + 1.0, 4.0, 56.0, 4, 23);
                assert!(
                    (base - wrap_u).abs() < 1e-5,
                    "brushed_metal noise must tile seamlessly in U: {base} vs {wrap_u}"
                );
                assert!(
                    (base - wrap_v).abs() < 1e-5,
                    "brushed_metal noise must tile seamlessly in V: {base} vs {wrap_v}"
                );
            }
        }

        // Verify baked texture edges wrap continuously without a seam jump.
        let mut lr_seam_sum = 0u64;
        for y in 0..h {
            let left = (y * w) * 4;
            let right = (y * w + (w - 1)) * 4;
            lr_seam_sum += baked.albedo_rgba8[left].abs_diff(baked.albedo_rgba8[right]) as u64;
        }
        let mut lr_interior_sum = 0u64;
        for y in 0..h {
            for x in 0..(w - 1) {
                let a = (y * w + x) * 4;
                let b = (y * w + x + 1) * 4;
                lr_interior_sum += baked.albedo_rgba8[a].abs_diff(baked.albedo_rgba8[b]) as u64;
            }
        }
        let lr_seam_mean = lr_seam_sum as f32 / h as f32;
        let lr_interior_mean = lr_interior_sum as f32 / (h * (w - 1)) as f32;
        assert!(
            lr_seam_mean <= lr_interior_mean * 2.5 + 1.0,
            "brushed_metal left/right seam discontinuity: seam={lr_seam_mean}, interior={lr_interior_mean}"
        );

        let mut tb_seam_sum = 0u64;
        for x in 0..w {
            let top = x * 4;
            let bottom = ((h - 1) * w + x) * 4;
            tb_seam_sum += baked.albedo_rgba8[top].abs_diff(baked.albedo_rgba8[bottom]) as u64;
        }
        let mut tb_interior_sum = 0u64;
        for y in 0..(h - 1) {
            for x in 0..w {
                let a = (y * w + x) * 4;
                let b = ((y + 1) * w + x) * 4;
                tb_interior_sum += baked.albedo_rgba8[a].abs_diff(baked.albedo_rgba8[b]) as u64;
            }
        }
        let tb_seam_mean = tb_seam_sum as f32 / w as f32;
        let tb_interior_mean = tb_interior_sum as f32 / ((h - 1) * w) as f32;
        assert!(
            tb_seam_mean <= tb_interior_mean * 2.5 + 1.0,
            "brushed_metal top/bottom seam discontinuity: seam={tb_seam_mean}, interior={tb_interior_mean}"
        );
    }

    #[test]
    fn wood_planks_fiber_noise_does_not_repeat_bands_and_tiles_seamlessly() {
        let graph = MaterialGraph::wood_planks();
        let baked = graph.bake(128, 128).expect("wood planks bake");
        assert_eq!(baked.albedo_rgba8.len(), 128 * 128 * 4);

        let mut max_full_diff = 0u8;
        for y in 0..(128 - 13) {
            for x in 0..128 {
                let i0 = (y * 128 + x) * 4;
                let i1 = ((y + 13) * 128 + x) * 4;
                for c in 0..3 {
                    max_full_diff = max_full_diff
                        .max(baked.albedo_rgba8[i0 + c].abs_diff(baked.albedo_rgba8[i1 + c]));
                }
            }
        }
        assert!(
            max_full_diff > 15,
            "wood_planks albedo should vary across vertical bands (max_diff={max_full_diff})"
        );

        // Isolate the fiber noise node mixed with WoodGrain and verify it does
        // not repeat 10x vertically or 2x horizontally.
        let fiber_id = graph
            .nodes
            .iter()
            .find_map(|node| match node {
                MatNode::Mix { a, b, .. }
                    if matches!(graph.nodes[a.0], MatNode::WoodGrain { .. }) =>
                {
                    Some(*b)
                }
                _ => None,
            })
            .expect("wood_planks must mix WoodGrain with a fiber noise node");
        let mut fiber_graph = graph.clone();
        fiber_graph.set_output(fiber_id);
        let fw = 64usize;
        let fh = 160usize;
        let fiber_baked = fiber_graph
            .bake(fw as u32, fh as u32)
            .expect("wood_planks isolated fiber bake");

        let mut max_fiber_v_diff = 0u8;
        for y in 0..(fh - 16) {
            for x in 0..fw {
                let i0 = (y * fw + x) * 4;
                let i1 = ((y + 16) * fw + x) * 4;
                max_fiber_v_diff = max_fiber_v_diff
                    .max(fiber_baked.albedo_rgba8[i0].abs_diff(fiber_baked.albedo_rgba8[i1]));
            }
        }
        assert!(
            max_fiber_v_diff > 15,
            "wood_planks fiber noise must not repeat 10x vertically (max_diff={max_fiber_v_diff})"
        );

        let mut max_fiber_u_diff = 0u8;
        for y in 0..fh {
            for x in 0..(fw - 32) {
                let i0 = (y * fw + x) * 4;
                let i1 = (y * fw + x + 32) * 4;
                max_fiber_u_diff = max_fiber_u_diff
                    .max(fiber_baked.albedo_rgba8[i0].abs_diff(fiber_baked.albedo_rgba8[i1]));
            }
        }
        assert!(
            max_fiber_u_diff > 15,
            "wood_planks fiber noise must not repeat 2x horizontally (max_diff={max_fiber_u_diff})"
        );

        // Verify exact seamless tiling of the anisotropic fiber noise across [0, 1].
        for yi in 0..8 {
            for xi in 0..8 {
                let u = (xi as f32 + 0.29) / 8.0;
                let v = (yi as f32 + 0.73) / 8.0;
                let base = perlin_fbm_aniso(u, v, 8.0, 40.0, 3, 59);
                let wrap_u = perlin_fbm_aniso(u + 1.0, v, 8.0, 40.0, 3, 59);
                let wrap_v = perlin_fbm_aniso(u, v + 1.0, 8.0, 40.0, 3, 59);
                assert!(
                    (base - wrap_u).abs() < 1e-5,
                    "wood_planks fiber noise must tile seamlessly in U: {base} vs {wrap_u}"
                );
                assert!(
                    (base - wrap_v).abs() < 1e-5,
                    "wood_planks fiber noise must tile seamlessly in V: {base} vs {wrap_v}"
                );
            }
        }
    }

    #[test]
    fn large_uv_scale_bakes_without_integer_overflow_panic() {
        // Periodic Perlin with huge UV scale and maximum octaves previously
        // saturated x0 to i32::MAX and panicked on (x0 + 1) in debug builds.
        let mut g = MaterialGraph::new();
        let tiled = g.add(MatNode::TileUv {
            input: None,
            scale_u: 1e6,
            scale_v: 1.0,
        });
        let noise = g.add(MatNode::PerlinNoise {
            uv: Some(tiled),
            scale: 4.0,
            octaves: 16,
            seed: 1,
        });
        let out = g.add(MatNode::PbrOutput {
            base_color: noise,
            metallic: None,
            roughness: Some(noise),
            height: Some(noise),
            normal_strength: 1.0,
        });
        g.set_output(out);

        let baked = g
            .bake(4, 4)
            .expect("large UV scale Perlin must bake cleanly");
        assert_eq!(baked.albedo_rgba8.len(), 4 * 4 * 4);
        assert!(baked
            .height_field
            .iter()
            .all(|h| h.is_finite() && (-1.0..=1.0).contains(h)));

        // Also cover AnisoPerlinNoise, non-periodic Perlin, Voronoi, Checker,
        // and Brick with extreme positive/negative UV scales.
        let mut extreme = MaterialGraph::new();
        let uv_aniso = extreme.add(MatNode::TileUv {
            input: None,
            scale_u: 1e6,
            scale_v: -1e6,
        });
        let aniso = extreme.add(MatNode::AnisoPerlinNoise {
            uv: Some(uv_aniso),
            scale_u: 4.0,
            scale_v: 56.0,
            octaves: 16,
            seed: 2,
        });
        let uv_huge = extreme.add(MatNode::TileUv {
            input: None,
            scale_u: 1e9,
            scale_v: 1e9,
        });
        let non_periodic = extreme.add(MatNode::PerlinNoise {
            uv: Some(uv_huge),
            scale: 4.5,
            octaves: 16,
            seed: 3,
        });
        let voronoi = extreme.add(MatNode::Voronoi {
            uv: Some(uv_huge),
            scale: 4.0,
            jitter: 0.8,
            seed: 4,
            edge_distance: true,
        });
        let uv_extreme = extreme.add(MatNode::TileUv {
            input: None,
            scale_u: 1e35,
            scale_v: 1e35,
        });
        let checker = extreme.add(MatNode::Checker {
            uv: Some(uv_extreme),
            scale: 1e12,
        });
        let brick = extreme.add(MatNode::Brick {
            uv: Some(uv_extreme),
            rows: 4.0,
            cols: 2.0,
            mortar: 0.1,
            bevel: 0.1,
        });
        let sum1 = extreme.add(MatNode::Add(aniso, non_periodic));
        let sum2 = extreme.add(MatNode::Add(voronoi, checker));
        let combined = extreme.add(MatNode::Mix {
            a: sum1,
            b: sum2,
            factor: brick,
        });
        let out2 = extreme.add(MatNode::PbrOutput {
            base_color: combined,
            metallic: Some(checker),
            roughness: Some(voronoi),
            height: Some(aniso),
            normal_strength: 1.0,
        });
        extreme.set_output(out2);

        let baked2 = extreme
            .bake(4, 4)
            .expect("extreme UV scales across all noise/pattern nodes must bake cleanly");
        assert_eq!(baked2.albedo_rgba8.len(), 4 * 4 * 4);
        assert!(baked2
            .height_field
            .iter()
            .all(|h| h.is_finite() && (-1.0..=1.0).contains(h)));
    }

    #[test]
    fn geometry_masks_flat_and_bilinear_sampling_clamp_and_normalize() {
        let flat = GeometryMasks::flat(4, 4);
        assert_eq!(flat.curvature.len(), 16);
        assert_eq!(flat.ambient_occlusion.len(), 16);
        assert_eq!(flat.world_position.len(), 16);
        assert_eq!(flat.world_normal.len(), 16);
        assert_eq!(flat.thickness.len(), 16);

        let mid = flat.sample(0.5, 0.5);
        assert!((mid.curvature - 0.5).abs() < 1e-6);
        assert!((mid.ambient_occlusion - 1.0).abs() < 1e-6);
        assert!((mid.thickness - 1.0).abs() < 1e-6);
        assert!((mid.world_normal[1] - 1.0).abs() < 1e-6);
        assert!((mid.world_position[0] - 0.5).abs() < 1e-5);
        assert!((mid.world_position[2] - 0.5).abs() < 1e-5);

        // 2x2 mask with distinct corners to test bilinear interpolation & normal normalization.
        let mut masks = GeometryMasks::flat(2, 2);
        masks.curvature = vec![0.1, 0.9, 0.3, 0.7];
        masks.ambient_occlusion = vec![0.2, 1.0, 0.6, 0.8];
        masks.thickness = vec![0.0, 1.0, 0.5, 0.5];
        masks.world_normal = vec![
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
        ];

        // Exact texel center (0, 0) at (0.25, 0.25).
        let c00 = masks.sample(0.25, 0.25);
        assert!((c00.curvature - 0.1).abs() < 1e-6);
        assert!((c00.ambient_occlusion - 0.2).abs() < 1e-6);
        assert!((c00.thickness - 0.0).abs() < 1e-6);
        assert!((c00.world_normal[0] - 1.0).abs() < 1e-6);

        // Center (0.5, 0.5) averages all four texels and normalizes world_normal.
        let center = masks.sample(0.5, 0.5);
        assert!((center.curvature - 0.5).abs() < 1e-5);
        assert!((center.ambient_occlusion - 0.65).abs() < 1e-5);
        assert!((center.thickness - 0.5).abs() < 1e-5);
        let nlen = (center.world_normal[0].powi(2)
            + center.world_normal[1].powi(2)
            + center.world_normal[2].powi(2))
        .sqrt();
        assert!(
            (nlen - 1.0).abs() < 1e-5,
            "sampled normal must be unit length, got {nlen}"
        );

        // Out-of-bounds UV clamps cleanly to border texels.
        let clamped = masks.sample(-10.0, 10.0);
        assert!((clamped.curvature - 0.3).abs() < 1e-6);
        assert!((clamped.ambient_occlusion - 0.6).abs() < 1e-6);
    }

    #[test]
    fn convex_edge_and_painted_worn_metal_expose_bare_metal_on_chamfers() {
        let mut masks = GeometryMasks::flat(16, 16);
        // Left half: flat painted panel (curvature = 0.50).
        // Right half: convex chamfer edge (curvature = 0.92).
        for y in 0..16 {
            for x in 0..16 {
                let idx = y * 16 + x;
                masks.curvature[idx] = if x >= 8 { 0.92 } else { 0.50 };
                masks.world_position[idx] = [x as f32 * 0.12, y as f32 * 0.12, 0.0];
            }
        }

        // Verify standalone ConvexEdge node directly.
        let mut edge_graph = MaterialGraph::new();
        let edge = edge_graph.add(MatNode::ConvexEdge {
            threshold: 0.60,
            sharpness: 4.0,
        });
        edge_graph.set_output(edge);
        let edge_baked = edge_graph
            .bake_with_geometry(16, 16, &masks)
            .expect("convex edge bake");
        let flat_mask = edge_baked.albedo_rgba8[(4 * 16 + 2) * 4];
        let chamfer_mask = edge_baked.albedo_rgba8[(4 * 16 + 12) * 4];
        assert_eq!(
            flat_mask, 0,
            "flat curvature 0.50 must stay below threshold"
        );
        assert!(
            chamfer_mask > 220,
            "chamfer curvature 0.92 must activate ConvexEdge mask, got {chamfer_mask}"
        );

        // Verify painted_worn_metal produces higher metallic & lower roughness on chamfers.
        let paint = Color::rgb(0.14, 0.34, 0.58);
        let bare_metal = Color::rgb(0.84, 0.86, 0.89);
        let grime = Color::rgb(0.10, 0.09, 0.08);
        let graph = MaterialGraph::painted_worn_metal(paint, bare_metal, grime);
        let baked = graph
            .bake_with_geometry(16, 16, &masks)
            .expect("painted_worn_metal bake");

        let mut flat_metal_sum = 0u32;
        let mut flat_rough_sum = 0u32;
        let mut chamfer_metal_sum = 0u32;
        let mut chamfer_rough_sum = 0u32;
        let mut count = 0u32;
        for y in 2..14 {
            for x in 1..6 {
                let idx4 = (y * 16 + x) * 4;
                flat_rough_sum += baked.metallic_roughness_rgba8[idx4 + 1] as u32;
                flat_metal_sum += baked.metallic_roughness_rgba8[idx4 + 2] as u32;
                count += 1;
            }
            for x in 10..15 {
                let idx4 = (y * 16 + x) * 4;
                chamfer_rough_sum += baked.metallic_roughness_rgba8[idx4 + 1] as u32;
                chamfer_metal_sum += baked.metallic_roughness_rgba8[idx4 + 2] as u32;
            }
        }
        let flat_metal = flat_metal_sum as f32 / count as f32;
        let flat_rough = flat_rough_sum as f32 / count as f32;
        let chamfer_metal = chamfer_metal_sum as f32 / count as f32;
        let chamfer_rough = chamfer_rough_sum as f32 / count as f32;

        assert!(
            chamfer_metal > flat_metal + 100.0,
            "chamfer metallic ({chamfer_metal}) must be much higher than flat panel ({flat_metal})"
        );
        assert!(
            chamfer_rough + 30.0 < flat_rough,
            "chamfer roughness ({chamfer_rough}) must be lower than flat paint ({flat_rough})"
        );
    }

    #[test]
    fn cavity_mask_darkens_albedo_and_raises_roughness_in_concave_recesses() {
        let mut masks = GeometryMasks::flat(16, 16);
        // Left half: exposed flat (ao = 0.98, curvature = 0.50).
        // Right half: deep occluded concave crevice (ao = 0.12, curvature = 0.15).
        for y in 0..16 {
            for x in 0..16 {
                let idx = y * 16 + x;
                if x >= 8 {
                    masks.ambient_occlusion[idx] = 0.12;
                    masks.curvature[idx] = 0.15;
                } else {
                    masks.ambient_occlusion[idx] = 0.98;
                    masks.curvature[idx] = 0.50;
                }
                masks.world_position[idx] = [x as f32 * 0.15, y as f32 * 0.15, 0.0];
            }
        }

        // Verify standalone CavityMask node.
        let mut cav_graph = MaterialGraph::new();
        let cav = cav_graph.add(MatNode::CavityMask {
            ao_weight: 0.65,
            curvature_weight: 0.35,
            contrast: 1.4,
        });
        cav_graph.set_output(cav);
        let cav_baked = cav_graph
            .bake_with_geometry(16, 16, &masks)
            .expect("cavity mask bake");
        let exposed_mask = cav_baked.albedo_rgba8[(4 * 16 + 2) * 4];
        let crevice_mask = cav_baked.albedo_rgba8[(4 * 16 + 12) * 4];
        assert!(
            exposed_mask < 10,
            "exposed flat should have near-zero cavity mask, got {exposed_mask}"
        );
        assert!(
            crevice_mask > 200,
            "occluded concave crevice should have strong cavity mask, got {crevice_mask}"
        );

        // Verify painted_worn_metal darkens albedo & raises roughness in crevices.
        let graph = MaterialGraph::painted_worn_metal(
            Color::rgb(0.62, 0.68, 0.72),
            Color::rgb(0.85, 0.87, 0.90),
            Color::rgb(0.10, 0.08, 0.06),
        );
        let baked = graph
            .bake_with_geometry(16, 16, &masks)
            .expect("painted_worn_metal crevice bake");

        let mut flat_luma = 0u32;
        let mut flat_rough = 0u32;
        let mut crevice_luma = 0u32;
        let mut crevice_rough = 0u32;
        let mut n = 0u32;
        for y in 2..14 {
            for x in 1..6 {
                let i = (y * 16 + x) * 4;
                flat_luma += baked.albedo_rgba8[i] as u32
                    + baked.albedo_rgba8[i + 1] as u32
                    + baked.albedo_rgba8[i + 2] as u32;
                flat_rough += baked.metallic_roughness_rgba8[i + 1] as u32;
                n += 1;
            }
            for x in 10..15 {
                let i = (y * 16 + x) * 4;
                crevice_luma += baked.albedo_rgba8[i] as u32
                    + baked.albedo_rgba8[i + 1] as u32
                    + baked.albedo_rgba8[i + 2] as u32;
                crevice_rough += baked.metallic_roughness_rgba8[i + 1] as u32;
            }
        }
        assert!(
            crevice_luma + 120 * n < flat_luma,
            "crevice albedo ({}) must be darker than exposed flat ({})",
            crevice_luma as f32 / n as f32,
            flat_luma as f32 / n as f32
        );
        assert!(
            crevice_rough > flat_rough + 60 * n,
            "crevice roughness ({}) must be higher than exposed flat ({})",
            crevice_rough as f32 / n as f32,
            flat_rough as f32 / n as f32
        );
    }

    #[test]
    fn triplanar_noise_is_continuous_and_varies_across_3d_world_position_at_constant_uv() {
        let mut g = MaterialGraph::new();
        let tri = g.add(MatNode::TriplanarNoise {
            scale: 2.5,
            blend_sharpness: 4.0,
            octaves: 3,
            seed: 42,
        });
        g.set_output(tri);

        let mut min_val = 1.0f32;
        let mut max_val = 0.0f32;
        let mut max_step_jump = 0.0f32;
        let mut prev: Option<f32> = None;

        // Sweep across 3D world_position & rotating normal while holding UV strictly constant (0.5, 0.5).
        let steps = 64usize;
        for i in 0..steps {
            let t = i as f32 / (steps - 1) as f32;
            let angle = t * std::f32::consts::FRAC_PI_2;
            let ctx = SurfaceContext {
                uv: [0.5, 0.5],
                curvature: 0.5,
                ambient_occlusion: 1.0,
                world_position: [t * 2.0, t * 1.3, (1.0 - t) * 1.7],
                world_normal: [angle.sin(), angle.cos(), 0.25],
                thickness: 1.0,
                baked_cavity: None,
            };
            let val = eval_node(&g.nodes[tri.0], None, &[], &ctx)[0];
            assert!(val.is_finite() && (0.0..=1.0).contains(&val));
            min_val = min_val.min(val);
            max_val = max_val.max(val);
            if let Some(p) = prev {
                max_step_jump = max_step_jump.max((val - p).abs());
            }
            prev = Some(val);
        }

        assert!(
            max_val - min_val > 0.25,
            "TriplanarNoise must vary across 3D world_position with constant UV (min={min_val}, max={max_val})"
        );
        assert!(
            max_step_jump < 0.15,
            "TriplanarNoise must be smooth/continuous across world_position & normal blend (max_step_jump={max_step_jump})"
        );
    }

    #[test]
    fn thickness_and_organic_creature_skin_tint_thin_regions_warmer_than_thick_torso() {
        let mut masks = GeometryMasks::flat(16, 16);
        // Left half: thin ear/wing region (thickness = 0.10).
        // Right half: thick torso region (thickness = 0.95).
        for y in 0..16 {
            for x in 0..16 {
                let idx = y * 16 + x;
                masks.thickness[idx] = if x < 8 { 0.10 } else { 0.95 };
                masks.world_position[idx] = [x as f32 * 0.1, y as f32 * 0.1, 0.25];
            }
        }

        let base_skin = Color::rgb(0.42, 0.56, 0.48);
        let cavity_tint = Color::rgb(0.14, 0.22, 0.18);
        let sss_tint = Color::rgb(0.96, 0.34, 0.20);
        let graph = MaterialGraph::organic_creature_skin(base_skin, cavity_tint, sss_tint);
        let baked = graph
            .bake_with_geometry(16, 16, &masks)
            .expect("organic_creature_skin bake");

        let mut thin_red_sum = 0i32;
        let mut thin_warmth_sum = 0i32;
        let mut thick_red_sum = 0i32;
        let mut thick_warmth_sum = 0i32;
        let mut count = 0i32;
        for y in 2..14 {
            for x in 1..6 {
                let i = (y * 16 + x) * 4;
                let r = baked.albedo_rgba8[i] as i32;
                let b = baked.albedo_rgba8[i + 2] as i32;
                thin_red_sum += r;
                thin_warmth_sum += r - b;
                count += 1;
            }
            for x in 10..15 {
                let i = (y * 16 + x) * 4;
                let r = baked.albedo_rgba8[i] as i32;
                let b = baked.albedo_rgba8[i + 2] as i32;
                thick_red_sum += r;
                thick_warmth_sum += r - b;
            }
        }

        let thin_red = thin_red_sum as f32 / count as f32;
        let thick_red = thick_red_sum as f32 / count as f32;
        let thin_warmth = thin_warmth_sum as f32 / count as f32;
        let thick_warmth = thick_warmth_sum as f32 / count as f32;
        assert!(
            thin_red > thick_red + 60.0,
            "thin ear/wing red channel ({thin_red}) must be much higher than thick torso ({thick_red})"
        );
        assert!(
            thin_warmth > thick_warmth + 80.0,
            "thin regions ({thin_warmth}) must be noticeably warmer (R - B) than thick torso ({thick_warmth})"
        );
    }

    #[test]
    fn decal_fabric_weave_upward_mask_layer_blend_modes_and_cycle_detection() {
        // 1. Rotated Decal stencil + LayerBlend compositing.
        let mut dg = MaterialGraph::new();
        let bg = dg.add(MatNode::ColorConst(Color::rgb(0.2, 0.2, 0.2)));
        let decal = dg.add(MatNode::Decal {
            uv: None,
            center: [0.5, 0.5],
            size: [0.4, 0.16],
            rotation_rad: std::f32::consts::FRAC_PI_2,
            color: Color::rgb(1.0, 0.8, 0.0),
            edge_hardness: 0.95,
        });
        let full_mask = dg.add(MatNode::Constant(1.0));
        let comp = dg.add(MatNode::LayerBlend {
            base: bg,
            top: decal,
            mask: full_mask,
            opacity: 1.0,
            mode: LayerBlendMode::Normal,
        });
        dg.set_output(comp);
        let decal_baked = dg.bake(32, 32).expect("decal bake");
        // Rotated 90 degrees: the 0.4 x 0.16 bar becomes tall (0.16 wide in U, 0.40 tall in V).
        let center_px = &decal_baked.albedo_rgba8[(16 * 32 + 16) * 4..(16 * 32 + 16) * 4 + 4];
        let vertical_tip_px = &decal_baked.albedo_rgba8[(11 * 32 + 16) * 4..(11 * 32 + 16) * 4 + 4];
        let horizontal_out_px =
            &decal_baked.albedo_rgba8[(16 * 32 + 11) * 4..(16 * 32 + 11) * 4 + 4];
        assert!(
            center_px[0] > 230 && center_px[1] > 180 && center_px[2] < 20,
            "decal center should be yellow, got {center_px:?}"
        );
        assert!(
            vertical_tip_px[0] > 230,
            "90-deg rotated decal should cover vertical tip, got {vertical_tip_px:?}"
        );
        assert!(
            horizontal_out_px[0] < 70,
            "90-deg rotated decal should leave horizontal outside as grey base, got {horizontal_out_px:?}"
        );

        // 2. FabricWeave produces alternating warp/weft relief in [0, 1].
        let mut fg = MaterialGraph::new();
        let weave = fg.add(MatNode::FabricWeave {
            uv: None,
            warp_scale: 8.0,
            weft_scale: 8.0,
            thread_contrast: 0.9,
        });
        let fout = fg.add(MatNode::PbrOutput {
            base_color: weave,
            metallic: None,
            roughness: Some(weave),
            height: Some(weave),
            normal_strength: 2.0,
        });
        fg.set_output(fout);
        let weave_baked = fg.bake(64, 64).expect("fabric weave bake");
        let min_h = weave_baked
            .height_field
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let max_h = weave_baked
            .height_field
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_h - min_h > 0.6,
            "FabricWeave should produce strong warp/weft height relief (min={min_h}, max={max_h})"
        );
        let normals = weave_baked.bake_normal_map();
        assert!(
            normals
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[0] != 128 || px[1] != 128),
            "FabricWeave height field should bake non-flat normals"
        );

        // 3. All LayerBlendMode variants produce expected exact channel math.
        let modes_and_expected: [(LayerBlendMode, f32); 7] = [
            (LayerBlendMode::Normal, 0.25),
            (LayerBlendMode::Multiply, 0.6 * 0.25),
            (LayerBlendMode::Screen, 1.0 - (1.0 - 0.6) * (1.0 - 0.25)),
            (
                LayerBlendMode::Overlay,
                1.0 - 2.0 * (1.0 - 0.6) * (1.0 - 0.25),
            ),
            (LayerBlendMode::Add, 0.85),
            (LayerBlendMode::Darken, 0.25),
            (LayerBlendMode::Lighten, 0.6),
        ];
        for (mode, expected) in modes_and_expected {
            let mut lg = MaterialGraph::new();
            let base = lg.add(MatNode::Constant(0.6));
            let top = lg.add(MatNode::Constant(0.25));
            let mask = lg.add(MatNode::Constant(1.0));
            let blend = lg.add(MatNode::LayerBlend {
                base,
                top,
                mask,
                opacity: 1.0,
                mode,
            });
            lg.set_output(blend);
            let baked = lg.bake(2, 2).expect("layer blend bake");
            let actual = baked.albedo_rgba8[0] as f32 / 255.0;
            assert!(
                (actual - expected).abs() < 0.01,
                "LayerBlendMode::{mode:?}: expected ~{expected}, got {actual}"
            );
        }

        // 4. Geometry query nodes: Curvature, AmbientOcclusion, WorldPosition, WorldNormal, UpwardMask.
        let mut geom_masks = GeometryMasks::flat(4, 4);
        for x in 0..4 {
            geom_masks.world_normal[x] = [0.0, 1.0, 0.0]; // top row: facing up
            geom_masks.world_normal[3 * 4 + x] = [1.0, 0.0, 0.0]; // bottom row: vertical side
        }
        let mut ug = MaterialGraph::new();
        let up = ug.add(MatNode::UpwardMask {
            threshold: 0.5,
            sharpness: 4.0,
        });
        let curv = ug.add(MatNode::Curvature);
        let ao = ug.add(MatNode::AmbientOcclusion);
        let wp = ug.add(MatNode::WorldPosition);
        let wn = ug.add(MatNode::WorldNormal);
        let _combined = ug.add(MatNode::Add(curv, ao));
        let _combined2 = ug.add(MatNode::Add(wp, wn));
        ug.set_output(up);
        let up_baked = ug
            .bake_with_geometry(4, 4, &geom_masks)
            .expect("upward mask bake");
        assert_eq!(up_baked.albedo_rgba8[0], 255);
        assert_eq!(up_baked.albedo_rgba8[(3 * 4) * 4], 0);

        // 5. Cycle detection catches cycles through RemapRange, LayerBlend, Decal, and FabricWeave.
        let mut cyc_remap = MaterialGraph::new();
        let r0 = cyc_remap.add(MatNode::RemapRange {
            input: MatNodeId(0),
            in_min: 0.0,
            in_max: 1.0,
            out_min: 0.0,
            out_max: 1.0,
            clamp: true,
        });
        cyc_remap.set_output(r0);
        assert_eq!(cyc_remap.validate(), Err(MaterialGraphError::CycleDetected));

        let mut cyc_blend = MaterialGraph::new();
        let c0 = cyc_blend.add(MatNode::Constant(0.5));
        let lb = cyc_blend.add(MatNode::LayerBlend {
            base: c0,
            top: c0,
            mask: MatNodeId(1),
            opacity: 1.0,
            mode: LayerBlendMode::Normal,
        });
        cyc_blend.set_output(lb);
        assert_eq!(cyc_blend.validate(), Err(MaterialGraphError::CycleDetected));

        let mut cyc_decal = MaterialGraph::new();
        let d0 = cyc_decal.add(MatNode::Decal {
            uv: Some(MatNodeId(0)),
            center: [0.5, 0.5],
            size: [0.2, 0.2],
            rotation_rad: 0.0,
            color: Color::WHITE,
            edge_hardness: 0.9,
        });
        cyc_decal.set_output(d0);
        assert_eq!(cyc_decal.validate(), Err(MaterialGraphError::CycleDetected));

        let mut cyc_weave = MaterialGraph::new();
        let w0 = cyc_weave.add(MatNode::FabricWeave {
            uv: Some(MatNodeId(0)),
            warp_scale: 8.0,
            weft_scale: 8.0,
            thread_contrast: 0.8,
        });
        cyc_weave.set_output(w0);
        assert_eq!(cyc_weave.validate(), Err(MaterialGraphError::CycleDetected));
    }

    #[test]
    fn uv_only_bake_matches_flat_geometry_masks_identically() {
        let flat_masks = GeometryMasks::flat(32, 32);
        for graph in [
            MaterialGraph::brick_wall(),
            MaterialGraph::brushed_metal(),
            MaterialGraph::cobblestone(),
            MaterialGraph::wood_planks(),
            MaterialGraph::rusted_iron(),
        ] {
            let uv_only = graph.bake(32, 32).expect("uv-only bake");
            let with_flat = graph
                .bake_with_geometry(32, 32, &flat_masks)
                .expect("flat geometry bake");
            assert_eq!(uv_only, with_flat);
        }
    }
}
