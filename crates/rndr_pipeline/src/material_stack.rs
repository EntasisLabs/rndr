//! Geometry-aware PBR material layer stacks, smart masks, wear generators,
//! and decal/weave recipes compiling to [`rndr_motion::MaterialGraph`].
//!
//! A [`MaterialStack`] is a serializable, bottom-to-top list of
//! [`MaterialLayer`]s. Each layer specifies its PBR [`LayerSurface`] channels
//! (base color, roughness, metallic, height offset, and optional triplanar
//! tonal variation), a [`StackBlendMode`], an opacity, a procedural
//! [`SmartMask`], and an optional painted [`CustomMaskBitmap`].
//!
//! Purely procedural stacks lower directly into [`rndr_motion::MaterialGraph`]
//! via [`MaterialStack::compile_to_material_graph`] and bake through
//! [`rndr_motion::MaterialGraph::bake_with_geometry`]. When any active layer
//! carries a [`CustomMaskBitmap`], [`MaterialStack::bake`] evaluates each
//! layer's procedural mask through [`rndr_motion::MaterialGraph`] and modulates
//! it by the bilinearly sampled bitmap so both paths share identical procedural
//! semantics.

use rndr_core::Color;
use rndr_motion::{
    BakedPbrMaps, GeometryMasks, MatNode, MatNodeId, MaterialGraph, MaterialLayerBlendMode,
};
use serde::{Deserialize, Serialize};

/// Minimum physically plausible PBR roughness (matching `rndr_motion` and glTF).
const MIN_ROUGHNESS: f32 = 0.04;

/// Default neutral linear grey albedo used when a stack has no active opaque base.
const NEUTRAL_ALBEDO: LinearRgb = LinearRgb::new(0.5, 0.5, 0.5);

/// Default neutral roughness used before any active layer is applied.
const NEUTRAL_ROUGHNESS: f32 = 0.5;

/// Serializable linear RGB color triple for PBR material parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinearRgb {
    /// Red channel in `[0.0, 1.0]`.
    pub r: f32,
    /// Green channel in `[0.0, 1.0]`.
    pub g: f32,
    /// Blue channel in `[0.0, 1.0]`.
    pub b: f32,
}

impl Default for LinearRgb {
    fn default() -> Self {
        NEUTRAL_ALBEDO
    }
}

impl LinearRgb {
    /// Constructs a [`LinearRgb`] color from red, green, and blue channels.
    #[inline]
    pub const fn new(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }

    /// Converts this material RGB triple into an opaque [`Color`].
    #[inline]
    pub fn to_color(self) -> Color {
        Color::rgb(self.r, self.g, self.b) // design-lint: Converts serialized RGB to Color.
    }

    /// Extracts the RGB channels of a [`Color`] into a [`LinearRgb`].
    #[inline]
    pub fn from_color(c: Color) -> Self {
        Self {
            r: c.r,
            g: c.g,
            b: c.b,
        }
    }
}

/// Per-layer compositing blend mode for albedo channels, mapping 1-to-1 onto
/// [`rndr_motion::MaterialLayerBlendMode`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StackBlendMode {
    /// Standard mask-weighted interpolation from base toward top.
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

impl StackBlendMode {
    /// Converts this stack blend mode into the corresponding
    /// [`MaterialLayerBlendMode`].
    #[inline]
    pub const fn to_material_blend_mode(self) -> MaterialLayerBlendMode {
        match self {
            Self::Normal => MaterialLayerBlendMode::Normal,
            Self::Multiply => MaterialLayerBlendMode::Multiply,
            Self::Screen => MaterialLayerBlendMode::Screen,
            Self::Overlay => MaterialLayerBlendMode::Overlay,
            Self::Add => MaterialLayerBlendMode::Add,
            Self::Darken => MaterialLayerBlendMode::Darken,
            Self::Lighten => MaterialLayerBlendMode::Lighten,
        }
    }
}

impl From<StackBlendMode> for MaterialLayerBlendMode {
    #[inline]
    fn from(mode: StackBlendMode) -> Self {
        mode.to_material_blend_mode()
    }
}

impl From<MaterialLayerBlendMode> for StackBlendMode {
    #[inline]
    fn from(mode: MaterialLayerBlendMode) -> Self {
        match mode {
            MaterialLayerBlendMode::Normal => Self::Normal,
            MaterialLayerBlendMode::Multiply => Self::Multiply,
            MaterialLayerBlendMode::Screen => Self::Screen,
            MaterialLayerBlendMode::Overlay => Self::Overlay,
            MaterialLayerBlendMode::Add => Self::Add,
            MaterialLayerBlendMode::Darken => Self::Darken,
            MaterialLayerBlendMode::Lighten => Self::Lighten,
        }
    }
}

/// PBR surface channel parameters contributed by a single [`MaterialLayer`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerSurface {
    /// Base albedo color for this layer.
    pub base_color: LinearRgb,
    /// Surface roughness in `0.04..=1.0`.
    pub roughness: f32,
    /// Metallic factor in `0.0..=1.0`.
    pub metallic: f32,
    /// Signed height/bump offset added proportionally to the layer's effective
    /// mask (`0.0` leaves underlying bump detail untouched).
    pub height_offset: f32,
    /// Optional triplanar tonal breakup amplitude in `0.0..=1.0`.
    pub color_variation: f32,
    /// World-space frequency of the triplanar tonal breakup noise.
    pub variation_scale: f32,
    /// Deterministic seed for the triplanar tonal breakup noise.
    pub variation_seed: u32,
}

impl LayerSurface {
    /// Constructs a uniform PBR layer surface with zero height offset and no
    /// tonal breakup.
    pub fn solid(base_color: LinearRgb, roughness: f32, metallic: f32) -> Self {
        Self {
            base_color,
            roughness: clamp_finite(roughness, MIN_ROUGHNESS, 1.0, NEUTRAL_ROUGHNESS),
            metallic: clamp_finite(metallic, 0.0, 1.0, 0.0),
            height_offset: 0.0,
            color_variation: 0.0,
            variation_scale: 8.0,
            variation_seed: 17,
        }
    }

    /// Sets the signed bump/height offset contributed by this layer.
    #[must_use]
    pub fn with_height(mut self, height_offset: f32) -> Self {
        self.height_offset = clamp_finite(height_offset, -1.0, 1.0, 0.0);
        self
    }

    /// Configures world-space triplanar tonal variation across this layer's
    /// base color.
    #[must_use]
    pub fn with_variation(mut self, amplitude: f32, scale: f32, seed: u32) -> Self {
        self.color_variation = clamp_finite(amplitude, 0.0, 1.0, 0.0);
        self.variation_scale = finite_or(scale, 8.0).max(1e-4);
        self.variation_seed = seed;
        self
    }
}

/// Composable, geometry-aware procedural mask expression driving where a
/// [`MaterialLayer`] applies across a 3D surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SmartMask {
    /// Full coverage (`1.0`) everywhere on the surface.
    Full,
    /// Uniform constant mask value in `[0.0, 1.0]`.
    Uniform(f32),
    /// Isolates convex chamfers and bevels (`MatNode::ConvexEdge`) broken up
    /// by world-space triplanar scratches.
    ChamferWear {
        /// Curvature threshold (`> 0.5` for convex edges).
        curvature_threshold: f32,
        /// Steepness of the convex curvature transition.
        sharpness: f32,
        /// World-space spatial frequency of scratch breakup noise.
        scratch_scale: f32,
        /// Scratch modulation contrast in `[0.0, 1.0]`.
        scratch_contrast: f32,
        /// Deterministic noise seed.
        seed: u32,
    },
    /// Hard-edged cellular flaking along convex edges revealing bare material
    /// underneath chipped paint.
    ChippedPaint {
        /// Curvature threshold (`> 0.5` for convex edges).
        curvature_threshold: f32,
        /// Steepness of the convex curvature transition.
        sharpness: f32,
        /// Spatial frequency of Voronoi paint chips.
        chip_scale: f32,
        /// Threshold in `[0.0, 1.0]` controlling how aggressively paint chips.
        chip_threshold: f32,
        /// Deterministic Voronoi and breakup seed.
        seed: u32,
    },
    /// Dirt, oil, and rust accumulating inside occluded concave crevices
    /// (`MatNode::CavityMask`) modulated by organic triplanar breakup.
    RecessGrime {
        /// Weight for ambient occlusion darkness `(1 - ao)`.
        ao_weight: f32,
        /// Weight for concave curvature `(0.5 - curvature) * 2`.
        curvature_weight: f32,
        /// Contrast shaping exponent for cavity isolation.
        contrast: f32,
        /// World-space frequency of organic breakup noise.
        breakup_scale: f32,
        /// Deterministic noise seed.
        seed: u32,
    },
    /// Upward-facing surface mask (`MatNode::UpwardMask`) for dust, ash, snow,
    /// or frost accumulation.
    TopDust {
        /// Minimum `world_normal.y` threshold to activate.
        normal_threshold: f32,
        /// Steepness of the upward normal falloff.
        sharpness: f32,
        /// World-space frequency of breakup noise.
        breakup_scale: f32,
        /// Deterministic noise seed.
        seed: u32,
    },
    /// Isolates thin organic anatomy (ears, wings, fins, membranes) by
    /// inverting and remapping [`MatNode::Thickness`].
    SubsurfaceThin {
        /// Thickness ceiling above which the mask reaches `0.0`.
        max_thickness: f32,
        /// Soft transition width below `max_thickness`.
        softness: f32,
    },
    /// Seamless 3-axis world-space Perlin fBm noise mask.
    TriplanarNoise {
        /// World-space noise frequency.
        scale: f32,
        /// Normal-weight blend sharpness exponent.
        blend_sharpness: f32,
        /// Number of fBm octaves (`1..=16`).
        octaves: u32,
        /// Deterministic noise seed.
        seed: u32,
    },
    /// Plain-weave warp/weft cloth height and relief mask.
    FabricWeave {
        /// Warp thread repeat count across unit U.
        warp_scale: f32,
        /// Weft thread repeat count across unit V.
        weft_scale: f32,
        /// Relief contrast between thread crowns and interstitial pores.
        thread_contrast: f32,
    },
    /// Rotated rectangular UV stencil decal mask.
    Decal {
        /// Decal center `[u, v]` in UV space.
        center: [f32; 2],
        /// Full width and height `[w, h]` in UV space.
        size: [f32; 2],
        /// Counter-clockwise rotation angle in radians around `center`.
        rotation_rad: f32,
        /// Edge crispness in `[0.0, 1.0]` (`1.0` = hard edge).
        edge_hardness: f32,
    },
    /// World-space vertical `Y` height band driven by [`MatNode::WorldPosition`]
    /// (for ground mud splash, waterline stains, or elevation wear).
    HeightBand {
        /// Lower world-Y bound of the band.
        min_y: f32,
        /// Upper world-Y bound of the band.
        max_y: f32,
        /// Soft feather distance outside `[min_y, max_y]`.
        softness: f32,
    },
    /// Complement (`1.0 - mask`) of an inner smart mask.
    Invert(Box<SmartMask>),
    /// Pointwise product (`a * b`) of two smart masks.
    Multiply(Box<SmartMask>, Box<SmartMask>),
    /// Pointwise maximum (`max(a, b)`) of two smart masks.
    Max(Box<SmartMask>, Box<SmartMask>),
    /// Cavity / occlusion mask for crevices. Uses a baked cavity map when
    /// [`GeometryMasks::cavity`] is present, otherwise AO and concave curvature.
    Cavity {
        /// Weight for ambient occlusion darkness `(1 - ao)`.
        ao_weight: f32,
        /// Weight for concave curvature `(0.5 - curvature) * 2`.
        curvature_weight: f32,
        /// Contrast shaping exponent for cavity isolation.
        contrast: f32,
    },
    /// Convex ridges and edges (`curvature > 0.5`) without scratch breakup.
    Convexity {
        /// Curvature threshold (`> 0.5` for convex edges).
        threshold: f32,
        /// Steepness of the convex curvature transition.
        sharpness: f32,
    },
    /// Concave folds and valleys (`curvature < 0.5`) without grime breakup.
    Concavity {
        /// Curvature threshold (`< 0.5` for concave folds).
        threshold: f32,
        /// Steepness of the concave curvature transition.
        sharpness: f32,
    },
    /// Ambient occlusion darkness (`1 - ao`) for contact shadows and sockets.
    Occlusion {
        /// Contrast shaping exponent.
        contrast: f32,
    },
    /// World-space vertical gradient. `1` at `to_y`, `0` at `from_y`.
    HeightGradient {
        /// World Y where the mask is `0`.
        from_y: f32,
        /// World Y where the mask is `1`.
        to_y: f32,
    },
    /// Worley/Voronoi cellular mask in UV space.
    Voronoi {
        /// Cellular tile count across unit UV.
        scale: f32,
        /// Feature-point jitter in `[0, 1]`.
        jitter: f32,
        /// When `true`, emits crack/border distance instead of cell interiors.
        edges: bool,
        /// Deterministic seed.
        seed: u32,
    },
    /// Gravity-aligned world-space streaks and drips.
    Streaks {
        /// Horizontal world-space frequency.
        scale: f32,
        /// Vertical stretch (`> 1` lengthens drips).
        stretch: f32,
        /// Deterministic seed.
        seed: u32,
    },
    /// Pointwise sum (`min(1, a + b)`) of two smart masks.
    Add(Box<SmartMask>, Box<SmartMask>),
    /// Pointwise difference (`max(0, a - b)`) of two smart masks.
    Subtract(Box<SmartMask>, Box<SmartMask>),
    /// Pointwise minimum (`min(a, b)`) of two smart masks.
    Min(Box<SmartMask>, Box<SmartMask>),
    /// Input/output levels with optional gamma (`< 1` lifts midtones).
    Levels {
        /// Mask being remapped.
        input: Box<SmartMask>,
        /// Input black point.
        low: f32,
        /// Input white point.
        high: f32,
        /// Gamma exponent applied after the linear remap.
        gamma: f32,
    },
    /// Multiplies a mask by triplanar noise so dirt and blood break up.
    Breakup {
        /// Mask being broken up.
        input: Box<SmartMask>,
        /// World-space noise frequency.
        scale: f32,
        /// How strongly noise modulates the mask, in `[0, 1]`.
        amount: f32,
        /// Deterministic seed.
        seed: u32,
    },
}

impl SmartMask {
    /// Wraps this mask in [`SmartMask::Invert`].
    #[must_use]
    pub fn inverted(self) -> Self {
        Self::Invert(Box::new(self))
    }

    /// Combines this mask with `other` using [`SmartMask::Multiply`].
    #[must_use]
    pub fn multiply(self, other: Self) -> Self {
        Self::Multiply(Box::new(self), Box::new(other))
    }

    /// Combines this mask with `other` using [`SmartMask::Max`].
    #[must_use]
    pub fn max(self, other: Self) -> Self {
        Self::Max(Box::new(self), Box::new(other))
    }

    /// Combines this mask with `other` using [`SmartMask::Add`].
    #[must_use]
    pub fn plus(self, other: Self) -> Self {
        Self::Add(Box::new(self), Box::new(other))
    }

    /// Combines this mask with `other` using [`SmartMask::Subtract`].
    #[must_use]
    pub fn subtract(self, other: Self) -> Self {
        Self::Subtract(Box::new(self), Box::new(other))
    }

    /// Combines this mask with `other` using [`SmartMask::Min`].
    #[must_use]
    pub fn min(self, other: Self) -> Self {
        Self::Min(Box::new(self), Box::new(other))
    }

    /// Remaps this mask through [`SmartMask::Levels`].
    #[must_use]
    pub fn levels(self, low: f32, high: f32, gamma: f32) -> Self {
        Self::Levels {
            input: Box::new(self),
            low,
            high,
            gamma,
        }
    }

    /// Breaks this mask up with triplanar noise.
    #[must_use]
    pub fn breakup(self, scale: f32, amount: f32, seed: u32) -> Self {
        Self::Breakup {
            input: Box::new(self),
            scale,
            amount,
            seed,
        }
    }

    /// Returns `true` when evaluating this mask needs mesh geometry channels.
    #[must_use]
    pub fn needs_geometry(&self) -> bool {
        match self {
            Self::Full
            | Self::Uniform(_)
            | Self::FabricWeave { .. }
            | Self::Decal { .. }
            | Self::Voronoi { .. } => false,
            Self::ChamferWear { .. }
            | Self::ChippedPaint { .. }
            | Self::RecessGrime { .. }
            | Self::TopDust { .. }
            | Self::SubsurfaceThin { .. }
            | Self::TriplanarNoise { .. }
            | Self::HeightBand { .. }
            | Self::Cavity { .. }
            | Self::Convexity { .. }
            | Self::Concavity { .. }
            | Self::Occlusion { .. }
            | Self::HeightGradient { .. }
            | Self::Streaks { .. } => true,
            Self::Invert(inner)
            | Self::Levels { input: inner, .. }
            | Self::Breakup { input: inner, .. } => inner.needs_geometry(),
            Self::Multiply(a, b)
            | Self::Max(a, b)
            | Self::Add(a, b)
            | Self::Subtract(a, b)
            | Self::Min(a, b) => a.needs_geometry() || b.needs_geometry(),
        }
    }
}

/// Optional per-layer 2D painted mask bitmap in UV space (`0.0..=1.0` per
/// texel) that multiplies on top of a layer's procedural [`SmartMask`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomMaskBitmap {
    /// Mask grid width in texels.
    pub width: u32,
    /// Mask grid height in texels.
    pub height: u32,
    /// Row-major scalar mask weights in `[0.0, 1.0]` of length `width * height`.
    pub values: Vec<f32>,
}

impl CustomMaskBitmap {
    /// Creates a validated [`CustomMaskBitmap`], verifying non-zero dimensions
    /// and that `values.len() == width * height`.
    pub fn new(width: u32, height: u32, values: Vec<f32>) -> Result<Self, String> {
        let total = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| "custom mask bitmap dimensions overflowed".to_string())?;
        if total == 0 {
            return Err("custom mask bitmap dimensions must be non-zero".to_string());
        }
        if values.len() != total {
            return Err(format!(
                "custom mask bitmap expected {total} values for {width}x{height}, got {}",
                values.len()
            ));
        }
        Ok(Self {
            width,
            height,
            values,
        })
    }

    /// Creates a [`CustomMaskBitmap`] filled with a uniform clamped `value`.
    pub fn uniform(width: u32, height: u32, value: f32) -> Self {
        let total = (width as usize).saturating_mul(height as usize);
        let v = clamp_finite(value, 0.0, 1.0, 0.0);
        Self {
            width,
            height,
            values: vec![v; total],
        }
    }

    /// Samples this bitmap at UV coordinates `(u, v)` using clamped texel-center
    /// bilinear interpolation, returning a scalar mask in `[0.0, 1.0]`.
    pub fn sample_bilinear(&self, u: f32, v: f32) -> f32 {
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 || self.values.is_empty() {
            return 0.0;
        }

        let uc = clamp_finite(u, 0.0, 1.0, 0.0);
        let vc = clamp_finite(v, 0.0, 1.0, 0.0);
        let fx = (uc * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let fy = (vc * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);

        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = (fx - x0 as f32).clamp(0.0, 1.0);
        let ty = (fy - y0 as f32).clamp(0.0, 1.0);

        let fetch = |x: usize, y: usize| -> f32 {
            self.values
                .get(y * w + x)
                .copied()
                .map_or(0.0, |val| clamp_finite(val, 0.0, 1.0, 0.0))
        };

        let v00 = fetch(x0, y0);
        let v10 = fetch(x1, y0);
        let v01 = fetch(x0, y1);
        let v11 = fetch(x1, y1);

        let top = v00 + (v10 - v00) * tx;
        let bot = v01 + (v11 - v01) * tx;
        (top + (bot - top) * ty).clamp(0.0, 1.0)
    }
}

/// Single composited layer inside a [`MaterialStack`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialLayer {
    /// Human-readable layer name.
    pub name: String,
    /// Whether this layer participates in compilation and baking.
    pub enabled: bool,
    /// Global layer opacity multiplier in `[0.0, 1.0]`.
    pub opacity: f32,
    /// Blend mode used when compositing this layer's albedo over lower layers.
    pub blend_mode: StackBlendMode,
    /// PBR channel parameters contributed by this layer.
    pub surface: LayerSurface,
    /// Geometry-aware procedural mask controlling where this layer applies.
    pub mask: SmartMask,
    /// Optional hand-painted UV mask multiplied on top of [`Self::mask`].
    pub custom_mask: Option<CustomMaskBitmap>,
}

impl MaterialLayer {
    /// Creates an enabled, full-opacity, `Normal`-blended [`MaterialLayer`].
    pub fn new(name: impl Into<String>, surface: LayerSurface, mask: SmartMask) -> Self {
        Self {
            name: name.into(),
            enabled: true,
            opacity: 1.0,
            blend_mode: StackBlendMode::Normal,
            surface,
            mask,
            custom_mask: None,
        }
    }

    /// Sets this layer's opacity (clamped to `[0.0, 1.0]`).
    #[must_use]
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = clamp_finite(opacity, 0.0, 1.0, 1.0);
        self
    }

    /// Sets this layer's albedo [`StackBlendMode`].
    #[must_use]
    pub fn with_blend_mode(mut self, blend_mode: StackBlendMode) -> Self {
        self.blend_mode = blend_mode;
        self
    }

    /// Sets whether this layer is enabled.
    #[must_use]
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Attaches a painted [`CustomMaskBitmap`] that multiplies on top of the
    /// procedural [`SmartMask`].
    #[must_use]
    pub fn with_custom_mask(mut self, bitmap: CustomMaskBitmap) -> Self {
        self.custom_mask = Some(bitmap);
        self
    }
}

fn default_patina_strength() -> f32 {
    1.0
}

/// Substance-style declarative, serializable PBR material layer stack
/// composited bottom-to-top and lowered into [`MaterialGraph`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialStack {
    /// Descriptive name for this material stack.
    pub name: String,
    /// Ordered layers composited from index `0` (bottom) to `len - 1` (top).
    pub layers: Vec<MaterialLayer>,
    /// Normal-map baking strength forwarded to [`BakedPbrMaps::normal_strength`].
    pub bump_strength: f32,
    /// Global weathering multiplier (`0.0..=1.0`) applied to all finish layers
    /// above index `0` (`0.0` = clean Base Finish, `1.0` = full Aged Finish).
    #[serde(default = "default_patina_strength")]
    pub patina_strength: f32,
}

impl MaterialStack {
    /// Creates an empty [`MaterialStack`] with default `bump_strength = 1.0`
    /// and `patina_strength = 1.0`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            layers: Vec::new(),
            bump_strength: 1.0,
            patina_strength: 1.0,
        }
    }

    /// Sets the tangent-space normal-map bump strength (`>= 0.0`).
    #[must_use]
    pub fn with_bump_strength(mut self, bump_strength: f32) -> Self {
        self.bump_strength = sanitize_bump_strength(bump_strength);
        self
    }

    /// Sets the global finish/weathering patina strength (`0.0..=1.0`).
    #[must_use]
    pub fn with_patina_strength(mut self, patina_strength: f32) -> Self {
        self.patina_strength = clamp_finite(patina_strength, 0.0, 1.0, 1.0);
        self
    }

    /// Mutably updates the global finish/weathering patina strength (`0.0..=1.0`).
    pub fn set_patina_strength(&mut self, patina_strength: f32) {
        self.patina_strength = clamp_finite(patina_strength, 0.0, 1.0, 1.0);
    }

    /// Computes the effective opacity of `layer` at `index`, scaling finish
    /// layers (`index > 0`) by [`Self::patina_strength`].
    #[inline]
    pub fn effective_layer_opacity(&self, index: usize, layer: &MaterialLayer) -> f32 {
        let base_opacity = clamp_finite(layer.opacity, 0.0, 1.0, 0.0);
        if index == 0 {
            base_opacity
        } else {
            let patina = clamp_finite(self.patina_strength, 0.0, 1.0, 1.0);
            (base_opacity * patina).clamp(0.0, 1.0)
        }
    }

    /// Appends a [`MaterialLayer`] to the top of the stack.
    pub fn push_layer(&mut self, layer: MaterialLayer) {
        self.layers.push(layer);
    }

    /// Builder helper appending a [`MaterialLayer`] to the top of the stack.
    #[must_use]
    pub fn with_layer(mut self, layer: MaterialLayer) -> Self {
        self.layers.push(layer);
        self
    }

    /// Enables or disables the layer at `index`.
    pub fn set_layer_enabled(&mut self, index: usize, enabled: bool) -> Result<(), String> {
        let layer = self
            .layers
            .get_mut(index)
            .ok_or_else(|| format!("material layer index {index} out of bounds"))?;
        layer.enabled = enabled;
        Ok(())
    }

    /// Sets the clamped opacity (`0.0..=1.0`) of the layer at `index`.
    pub fn set_layer_opacity(&mut self, index: usize, opacity: f32) -> Result<(), String> {
        let layer = self
            .layers
            .get_mut(index)
            .ok_or_else(|| format!("material layer index {index} out of bounds"))?;
        layer.opacity = clamp_finite(opacity, 0.0, 1.0, 0.0);
        Ok(())
    }

    /// Reorders the layer at `from` to index `to` in the stack.
    pub fn move_layer(&mut self, from: usize, to: usize) -> Result<(), String> {
        let len = self.layers.len();
        if from >= len {
            return Err(format!(
                "source layer index {from} out of bounds for stack of length {len}"
            ));
        }
        if to >= len {
            return Err(format!(
                "target layer index {to} out of bounds for stack of length {len}"
            ));
        }
        if from != to {
            let layer = self.layers.remove(from);
            self.layers.insert(to, layer);
        }
        Ok(())
    }

    /// Lowers all active procedural layers into a validated executable
    /// [`MaterialGraph`] with albedo, metallic, roughness, and height outputs.
    pub fn compile_to_material_graph(&self) -> Result<MaterialGraph, String> {
        let mut g = MaterialGraph::new();

        let mut cur_color = g.add(MatNode::ColorConst(NEUTRAL_ALBEDO.to_color()));
        let mut cur_rough = g.add(MatNode::Constant(NEUTRAL_ROUGHNESS));
        let mut cur_metal = g.add(MatNode::Constant(0.0));
        let mut cur_height = g.add(MatNode::Constant(0.0));
        let mut has_base = false;

        for (index, layer) in self.layers.iter().enumerate() {
            if !layer.enabled {
                continue;
            }
            let opacity = self.effective_layer_opacity(index, layer);
            if opacity <= 0.0 {
                continue;
            }

            let layer_color = lower_surface_color(&mut g, &layer.surface);
            let layer_rough = g.add(MatNode::Constant(clamp_finite(
                layer.surface.roughness,
                MIN_ROUGHNESS,
                1.0,
                NEUTRAL_ROUGHNESS,
            )));
            let layer_metal = g.add(MatNode::Constant(clamp_finite(
                layer.surface.metallic,
                0.0,
                1.0,
                0.0,
            )));
            let height_offset = clamp_finite(layer.surface.height_offset, -1.0, 1.0, 0.0);

            if !has_base
                && matches!(layer.mask, SmartMask::Full)
                && (opacity - 1.0).abs() <= f32::EPSILON
                && layer.blend_mode == StackBlendMode::Normal
            {
                cur_color = layer_color;
                cur_rough = layer_rough;
                cur_metal = layer_metal;
                cur_height = if height_offset.abs() > 1e-6 {
                    g.add(MatNode::Constant(height_offset))
                } else {
                    g.add(MatNode::Constant(0.0))
                };
                has_base = true;
                continue;
            }

            let mask_node = lower_smart_mask(&mut g, &layer.mask);
            cur_color = g.add(MatNode::LayerBlend {
                base: cur_color,
                top: layer_color,
                mask: mask_node,
                opacity,
                mode: layer.blend_mode.to_material_blend_mode(),
            });
            cur_rough = g.add(MatNode::LayerBlend {
                base: cur_rough,
                top: layer_rough,
                mask: mask_node,
                opacity,
                mode: MaterialLayerBlendMode::Normal,
            });
            cur_metal = g.add(MatNode::LayerBlend {
                base: cur_metal,
                top: layer_metal,
                mask: mask_node,
                opacity,
                mode: MaterialLayerBlendMode::Normal,
            });

            if height_offset.abs() > 1e-6 {
                let scale = g.add(MatNode::Constant(height_offset * opacity));
                let delta = g.add(MatNode::Multiply(mask_node, scale));
                cur_height = g.add(MatNode::Add(cur_height, delta));
            }
            has_base = true;
        }

        let final_color = g.add(MatNode::Clamp {
            input: cur_color,
            min: 0.0,
            max: 1.0,
        });
        let final_rough = g.add(MatNode::Clamp {
            input: cur_rough,
            min: MIN_ROUGHNESS,
            max: 1.0,
        });
        let final_metal = g.add(MatNode::Clamp {
            input: cur_metal,
            min: 0.0,
            max: 1.0,
        });
        let final_height = g.add(MatNode::Clamp {
            input: cur_height,
            min: -1.0,
            max: 1.0,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color: final_color,
            metallic: Some(final_metal),
            roughness: Some(final_rough),
            height: Some(final_height),
            normal_strength: sanitize_bump_strength(self.bump_strength),
        });
        g.set_output(out);
        g.validate().map_err(|err| err.to_string())?;
        Ok(g)
    }

    /// Evaluates the full material stack (including any [`CustomMaskBitmap`]
    /// overrides) against `masks` into [`BakedPbrMaps`].
    ///
    /// When no active layer carries a [`CustomMaskBitmap`], this delegates
    /// directly to [`Self::compile_to_material_graph`] followed by
    /// [`MaterialGraph::bake_with_geometry`] for single-source-of-truth parity.
    pub fn bake(
        &self,
        width: u32,
        height: u32,
        masks: &GeometryMasks,
    ) -> Result<BakedPbrMaps, String> {
        let has_custom_mask = self.layers.iter().enumerate().any(|(idx, layer)| {
            layer.enabled
                && self.effective_layer_opacity(idx, layer) > 0.0
                && layer.custom_mask.is_some()
        });

        if !has_custom_mask {
            let graph = self.compile_to_material_graph()?;
            return graph
                .bake_with_geometry(width, height, masks)
                .map_err(|err| err.to_string());
        }

        self.bake_with_custom_masks(width, height, masks)
    }

    fn bake_with_custom_masks(
        &self,
        width: u32,
        height: u32,
        masks: &GeometryMasks,
    ) -> Result<BakedPbrMaps, String> {
        let total = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| "material bake dimensions overflowed".to_string())?;
        if total == 0 || total.checked_mul(4).is_none() {
            return Err("material bake dimensions must be non-zero".to_string());
        }

        let mut albedo = vec![[NEUTRAL_ALBEDO.r, NEUTRAL_ALBEDO.g, NEUTRAL_ALBEDO.b]; total];
        let mut roughness = vec![NEUTRAL_ROUGHNESS; total];
        let mut metallic = vec![0.0f32; total];
        let mut height_field = vec![0.0f32; total];

        let inv_w = 1.0 / width as f32;
        let inv_h = 1.0 / height as f32;
        let w = width as usize;

        for (index, layer) in self.layers.iter().enumerate() {
            if !layer.enabled {
                continue;
            }
            let opacity = self.effective_layer_opacity(index, layer);
            if opacity <= 0.0 {
                continue;
            }

            let proc_mask = eval_smart_mask_field(&layer.mask, width, height, masks)?;
            let variation_field = eval_variation_field(&layer.surface, width, height, masks)?;

            let layer_rough = clamp_finite(
                layer.surface.roughness,
                MIN_ROUGHNESS,
                1.0,
                NEUTRAL_ROUGHNESS,
            );
            let layer_metal = clamp_finite(layer.surface.metallic, 0.0, 1.0, 0.0);
            let height_offset = clamp_finite(layer.surface.height_offset, -1.0, 1.0, 0.0);
            let base_c = layer.surface.base_color;
            let amp = clamp_finite(layer.surface.color_variation, 0.0, 1.0, 0.0);
            let var_lo = (1.0 - amp).max(0.0);
            let var_hi = 1.0 + amp;

            for idx in 0..total {
                let m_proc = match &proc_mask {
                    MaskField::Constant(c) => *c,
                    MaskField::Buffer(buf) => clamp_finite(buf[idx], 0.0, 1.0, 0.0),
                };

                let m_custom = match &layer.custom_mask {
                    Some(bitmap) => {
                        let x = idx % w;
                        let y = idx / w;
                        let u = (x as f32 + 0.5) * inv_w;
                        let v = (y as f32 + 0.5) * inv_h;
                        bitmap.sample_bilinear(u, v)
                    }
                    None => 1.0,
                };

                let mask_val = (m_proc * m_custom).clamp(0.0, 1.0);
                let factor = (mask_val * opacity).clamp(0.0, 1.0);
                if factor <= 0.0 {
                    continue;
                }

                let top_rgb = match &variation_field {
                    Some(var_buf) => {
                        let n = clamp_finite(var_buf[idx], 0.0, 1.0, 0.5);
                        let scale = var_lo + (var_hi - var_lo) * n;
                        [
                            (finite_or(base_c.r, 0.0) * scale).clamp(0.0, 1.0),
                            (finite_or(base_c.g, 0.0) * scale).clamp(0.0, 1.0),
                            (finite_or(base_c.b, 0.0) * scale).clamp(0.0, 1.0),
                        ]
                    }
                    None => [
                        finite_or(base_c.r, 0.0),
                        finite_or(base_c.g, 0.0),
                        finite_or(base_c.b, 0.0),
                    ],
                };

                let base_rgb = albedo[idx];
                albedo[idx] = [
                    blend_channel(base_rgb[0], top_rgb[0], factor, layer.blend_mode),
                    blend_channel(base_rgb[1], top_rgb[1], factor, layer.blend_mode),
                    blend_channel(base_rgb[2], top_rgb[2], factor, layer.blend_mode),
                ];

                roughness[idx] += (layer_rough - roughness[idx]) * factor;
                metallic[idx] += (layer_metal - metallic[idx]) * factor;

                if height_offset.abs() > 1e-6 {
                    height_field[idx] += mask_val * (height_offset * opacity);
                }
            }
        }

        let mut albedo_rgba8 = vec![0u8; total * 4];
        let mut metallic_roughness_rgba8 = vec![0u8; total * 4];

        let (albedo_chunks, _) = albedo_rgba8.as_chunks_mut::<4>();
        let (mr_chunks, _) = metallic_roughness_rgba8.as_chunks_mut::<4>();

        for idx in 0..total {
            let c = albedo[idx];
            albedo_chunks[idx] = [
                encode_u8(clamp_finite(c[0], 0.0, 1.0, 0.0)),
                encode_u8(clamp_finite(c[1], 0.0, 1.0, 0.0)),
                encode_u8(clamp_finite(c[2], 0.0, 1.0, 0.0)),
                255,
            ];
            let rough_u8 = encode_u8(clamp_finite(
                roughness[idx],
                MIN_ROUGHNESS,
                1.0,
                NEUTRAL_ROUGHNESS,
            ));
            let metal_u8 = encode_u8(clamp_finite(metallic[idx], 0.0, 1.0, 0.0));
            mr_chunks[idx] = [255, rough_u8, metal_u8, 255];
            height_field[idx] = clamp_finite(height_field[idx], -1.0, 1.0, 0.0);
        }

        Ok(BakedPbrMaps {
            width,
            height,
            albedo_rgba8,
            metallic_roughness_rgba8,
            height_field,
            normal_strength: sanitize_bump_strength(self.bump_strength),
        })
    }

    /// Production smart material recipe for weathered mecha/robot armor:
    ///
    /// 1. Base painted armor with subtle triplanar tonal breakup
    /// 2. Concave recess rust buildup
    /// 3. Deep crevice oil grime
    /// 4. Convex chamfer edge scratches revealing bare metallic steel
    /// 5. Hard-edged chipped paint flakes along exposed bevels
    /// 6. Stencil emblem decal worn away naturally across scratched edges and
    ///    grimy recesses
    pub fn worn_robot_armor(
        paint: LinearRgb,
        bare_steel: LinearRgb,
        rust: LinearRgb,
        grime: LinearRgb,
        decal_accent: LinearRgb,
    ) -> Self {
        let chamfer_mask = SmartMask::ChamferWear {
            curvature_threshold: 0.58,
            sharpness: 4.5,
            scratch_scale: 12.0,
            scratch_contrast: 0.55,
            seed: 401,
        };
        let recess_mask = SmartMask::RecessGrime {
            ao_weight: 0.75,
            curvature_weight: 0.25,
            contrast: 1.5,
            breakup_scale: 5.5,
            seed: 307,
        };
        let decal_mask = SmartMask::Decal {
            center: [0.5, 0.5],
            size: [0.22, 0.12],
            rotation_rad: 0.0,
            edge_hardness: 0.92,
        }
        .multiply(chamfer_mask.clone().max(recess_mask.clone()).inverted());

        Self::new("Worn Robot Armor")
            .with_bump_strength(2.0)
            .with_layer(MaterialLayer::new(
                "Base Painted Armor",
                LayerSurface::solid(paint, 0.44, 0.10)
                    .with_height(0.35)
                    .with_variation(0.08, 6.0, 101),
                SmartMask::Full,
            ))
            .with_layer(
                MaterialLayer::new(
                    "Recess Rust",
                    LayerSurface::solid(rust, 0.88, 0.04)
                        .with_height(-0.08)
                        .with_variation(0.14, 10.0, 209),
                    SmartMask::RecessGrime {
                        ao_weight: 0.55,
                        curvature_weight: 0.45,
                        contrast: 1.35,
                        breakup_scale: 7.5,
                        seed: 203,
                    },
                )
                .with_opacity(0.72),
            )
            .with_layer(
                MaterialLayer::new(
                    "Recess Oil Grime",
                    LayerSurface::solid(grime, 0.94, 0.02)
                        .with_height(-0.06)
                        .with_variation(0.10, 9.0, 311),
                    recess_mask,
                )
                .with_opacity(0.84),
            )
            .with_layer(
                MaterialLayer::new(
                    "Chamfer Edge Scratches",
                    LayerSurface::solid(bare_steel, 0.20, 0.94)
                        .with_height(-0.18)
                        .with_variation(0.06, 14.0, 409),
                    chamfer_mask,
                )
                .with_opacity(0.95),
            )
            .with_layer(MaterialLayer::new(
                "Chipped Paint Flakes",
                LayerSurface::solid(bare_steel, 0.16, 0.96).with_height(-0.22),
                SmartMask::ChippedPaint {
                    curvature_threshold: 0.62,
                    sharpness: 5.0,
                    chip_scale: 10.0,
                    chip_threshold: 0.42,
                    seed: 503,
                },
            ))
            .with_layer(
                MaterialLayer::new(
                    "Stencil Emblem Decal",
                    LayerSurface::solid(decal_accent, 0.50, 0.05).with_height(0.03),
                    decal_mask,
                )
                .with_opacity(0.92),
            )
    }

    /// Production smart material recipe for organic creature hide and skin:
    ///
    /// 1. Base mottled hide with seamless world-space tonal variation
    /// 2. Triplanar skin pores adding micro-roughness and bump relief
    /// 3. Concave cavity darkening inside deep skin folds and crevices
    /// 4. Subsurface warmth across thin membranes (ears, wings, fins)
    /// 5. Convex ridge highlights along bony crests and knuckles
    pub fn organic_creature_hide(
        base_skin: LinearRgb,
        cavity_grime: LinearRgb,
        subsurface_warm: LinearRgb,
        ridge_wear: LinearRgb,
    ) -> Self {
        Self::new("Organic Creature Hide")
            .with_bump_strength(1.8)
            .with_layer(MaterialLayer::new(
                "Base Organic Hide",
                LayerSurface::solid(base_skin, 0.48, 0.0)
                    .with_height(0.15)
                    .with_variation(0.10, 12.0, 601),
                SmartMask::Full,
            ))
            .with_layer(
                MaterialLayer::new(
                    "Triplanar Skin Pores",
                    LayerSurface::solid(base_skin, 0.62, 0.0).with_height(0.28),
                    SmartMask::TriplanarNoise {
                        scale: 22.0,
                        blend_sharpness: 4.0,
                        octaves: 4,
                        seed: 613,
                    },
                )
                .with_opacity(0.35),
            )
            .with_layer(
                MaterialLayer::new(
                    "Concave Cavity Darkening",
                    LayerSurface::solid(cavity_grime, 0.84, 0.0).with_height(-0.14),
                    SmartMask::RecessGrime {
                        ao_weight: 0.70,
                        curvature_weight: 0.30,
                        contrast: 1.4,
                        breakup_scale: 8.0,
                        seed: 619,
                    },
                )
                .with_opacity(0.86),
            )
            .with_layer(
                MaterialLayer::new(
                    "Subsurface Thin Membrane",
                    LayerSurface::solid(subsurface_warm, 0.36, 0.0),
                    SmartMask::SubsurfaceThin {
                        max_thickness: 0.55,
                        softness: 0.40,
                    },
                )
                .with_opacity(0.80),
            )
            .with_layer(
                MaterialLayer::new(
                    "Convex Ridge Highlight",
                    LayerSurface::solid(ridge_wear, 0.38, 0.0).with_height(0.06),
                    SmartMask::ChamferWear {
                        curvature_threshold: 0.60,
                        sharpness: 3.5,
                        scratch_scale: 9.0,
                        scratch_contrast: 0.35,
                        seed: 631,
                    },
                )
                .with_opacity(0.55),
            )
    }

    /// Production smart material recipe for tactical woven cloth and gear:
    ///
    /// 1. Base woven fabric with subtle tonal breakup
    /// 2. Plain-weave warp/weft thread crown relief and sheen
    /// 3. Edge fray wear along convex seams and hems
    /// 4. Ground-level mud splash ([`SmartMask::HeightBand`]) combined with
    ///    recess dirt inside folds
    pub fn tactical_woven_cloth(fabric: LinearRgb, wear_tint: LinearRgb, mud: LinearRgb) -> Self {
        let mud_mask = SmartMask::HeightBand {
            min_y: -0.5,
            max_y: 0.35,
            softness: 0.20,
        }
        .max(SmartMask::RecessGrime {
            ao_weight: 0.70,
            curvature_weight: 0.30,
            contrast: 1.5,
            breakup_scale: 7.0,
            seed: 739,
        });

        Self::new("Tactical Woven Cloth")
            .with_bump_strength(2.2)
            .with_layer(MaterialLayer::new(
                "Base Woven Fabric",
                LayerSurface::solid(fabric, 0.88, 0.0).with_variation(0.06, 7.0, 701),
                SmartMask::Full,
            ))
            .with_layer(
                MaterialLayer::new(
                    "Warp & Weft Thread Relief",
                    LayerSurface::solid(wear_tint, 0.76, 0.0).with_height(0.45),
                    SmartMask::FabricWeave {
                        warp_scale: 28.0,
                        weft_scale: 28.0,
                        thread_contrast: 0.85,
                    },
                )
                .with_opacity(0.45)
                .with_blend_mode(StackBlendMode::Screen),
            )
            .with_layer(
                MaterialLayer::new(
                    "Edge Fray Wear",
                    LayerSurface::solid(wear_tint, 0.92, 0.0).with_height(0.05),
                    SmartMask::ChamferWear {
                        curvature_threshold: 0.58,
                        sharpness: 3.5,
                        scratch_scale: 14.0,
                        scratch_contrast: 0.55,
                        seed: 719,
                    },
                )
                .with_opacity(0.65),
            )
            .with_layer(
                MaterialLayer::new(
                    "Ground Mud Splash & Recess Dirt",
                    LayerSurface::solid(mud, 0.95, 0.0)
                        .with_height(0.12)
                        .with_variation(0.14, 8.0, 733),
                    mud_mask,
                )
                .with_opacity(0.85),
            )
    }

    /// Production preset inspired by faceted industrial cobalt-and-graphite
    /// robotics (`AXLE_07` look-dev):
    /// 1. Base anodized cobalt bodywork coating
    /// 2. Coating tonal variation (`TriplanarNoise`, `Normal`)
    /// 3. Chamfer rub (`ChamferWear`, `Screen`) gleaming along beveled edges
    /// 4. Recess buildup (`RecessGrime`, `Multiply`) inside joints & seams
    /// 5. Hub tarnish (`RecessGrime`, `Overlay`) around mechanical collars
    /// 6. Fine micro-scuffs (`ChamferWear`, `Add`) along narrow top facets
    /// 7. Tread dust (`HeightBand` + `TopDust`, `Normal`) near lower chassis
    pub fn cobalt_axle_mech(
        cobalt: LinearRgb,
        chamfer_steel: LinearRgb,
        recess_soot: LinearRgb,
        hub_tarnish: LinearRgb,
        tread_dust: LinearRgb,
    ) -> Self {
        let dust_mask = SmartMask::HeightBand {
            min_y: -0.25,
            max_y: 0.45,
            softness: 0.28,
        }
        .max(SmartMask::TopDust {
            normal_threshold: 0.72,
            sharpness: 3.4,
            breakup_scale: 9.0,
            seed: 851,
        });

        Self::new("AXLE_07 Cobalt Bodywork")
            .with_bump_strength(1.65)
            .with_patina_strength(0.65)
            .with_layer(MaterialLayer::new(
                "Base Cobalt Coating",
                LayerSurface::solid(cobalt, 0.30, 0.62)
                    .with_height(0.10)
                    .with_variation(0.04, 6.0, 801),
                SmartMask::Full,
            ))
            .with_layer(
                MaterialLayer::new(
                    "Coating Variation",
                    LayerSurface::solid(
                        LinearRgb::new(
                            (cobalt.r * 1.28).min(1.0),
                            (cobalt.g * 1.26).min(1.0),
                            (cobalt.b * 1.22).min(1.0),
                        ),
                        0.34,
                        0.58,
                    ),
                    SmartMask::TriplanarNoise {
                        scale: 11.0,
                        blend_sharpness: 2.5,
                        octaves: 4,
                        seed: 811,
                    },
                )
                .with_opacity(0.32),
            )
            .with_layer(
                MaterialLayer::new(
                    "Chamfer Rub",
                    LayerSurface::solid(chamfer_steel, 0.16, 0.94)
                        .with_height(-0.14)
                        .with_variation(0.08, 22.0, 823),
                    SmartMask::ChamferWear {
                        curvature_threshold: 0.56,
                        sharpness: 5.2,
                        scratch_scale: 16.0,
                        scratch_contrast: 0.48,
                        seed: 827,
                    },
                )
                .with_opacity(0.92)
                .with_blend_mode(StackBlendMode::Screen),
            )
            .with_layer(
                MaterialLayer::new(
                    "Recess Buildup",
                    LayerSurface::solid(recess_soot, 0.88, 0.08).with_height(-0.08),
                    SmartMask::RecessGrime {
                        ao_weight: 0.72,
                        curvature_weight: 0.28,
                        contrast: 1.85,
                        breakup_scale: 9.0,
                        seed: 839,
                    },
                )
                .with_opacity(0.86)
                .with_blend_mode(StackBlendMode::Multiply),
            )
            .with_layer(
                MaterialLayer::new(
                    "Hub Tarnish",
                    LayerSurface::solid(hub_tarnish, 0.54, 0.42).with_height(-0.04),
                    SmartMask::RecessGrime {
                        ao_weight: 0.45,
                        curvature_weight: 0.55,
                        contrast: 1.35,
                        breakup_scale: 14.0,
                        seed: 853,
                    },
                )
                .with_opacity(0.55)
                .with_blend_mode(StackBlendMode::Overlay),
            )
            .with_layer(
                MaterialLayer::new(
                    "Fine Scuffs",
                    LayerSurface::solid(chamfer_steel, 0.20, 0.88).with_height(-0.08),
                    SmartMask::ChamferWear {
                        curvature_threshold: 0.60,
                        sharpness: 6.5,
                        scratch_scale: 34.0,
                        scratch_contrast: 0.78,
                        seed: 863,
                    },
                )
                .with_opacity(0.45)
                .with_blend_mode(StackBlendMode::Add),
            )
            .with_layer(
                MaterialLayer::new(
                    "Tread Dust",
                    LayerSurface::solid(tread_dust, 0.92, 0.02)
                        .with_height(0.06)
                        .with_variation(0.12, 10.0, 877),
                    dust_mask,
                )
                .with_opacity(0.38),
            )
    }

    /// Production preset for dark-fantasy high-density ossified creature flesh:
    /// 1. Pale ash-grey fibrous base flesh
    /// 2. High-frequency triplanar muscle striation & scar micro-relief
    /// 3. Deep necrotic crevice darkening inside rib valleys & joints
    /// 4. Venous crimson subsurface undertone along thin membranes & tendons
    /// 5. Bleached bony ridge highlights along ribs, horns & scar crests
    pub fn ossified_brute_flesh(
        pale_flesh: LinearRgb,
        necrosis_crevice: LinearRgb,
        bleached_bone: LinearRgb,
        venous_blood: LinearRgb,
    ) -> Self {
        Self::new("Ossified Brute Flesh")
            .with_bump_strength(2.4)
            .with_patina_strength(0.88)
            .with_layer(MaterialLayer::new(
                "Base Pale Ash Flesh",
                LayerSurface::solid(pale_flesh, 0.62, 0.0)
                    .with_height(0.12)
                    .with_variation(0.12, 11.0, 907),
                SmartMask::Full,
            ))
            .with_layer(
                MaterialLayer::new(
                    "Muscle Striation Relief",
                    LayerSurface::solid(
                        LinearRgb::new(
                            pale_flesh.r * 0.84,
                            pale_flesh.g * 0.82,
                            pale_flesh.b * 0.80,
                        ),
                        0.72,
                        0.0,
                    )
                    .with_height(0.34),
                    SmartMask::TriplanarNoise {
                        scale: 28.0,
                        blend_sharpness: 3.2,
                        octaves: 4,
                        seed: 919,
                    },
                )
                .with_opacity(0.46),
            )
            .with_layer(
                MaterialLayer::new(
                    "Necrotic Crevice Grime",
                    LayerSurface::solid(necrosis_crevice, 0.86, 0.0)
                        .with_height(-0.20)
                        .with_variation(0.14, 15.0, 929),
                    SmartMask::RecessGrime {
                        ao_weight: 0.68,
                        curvature_weight: 0.32,
                        contrast: 1.95,
                        breakup_scale: 12.0,
                        seed: 937,
                    },
                )
                .with_opacity(0.92)
                .with_blend_mode(StackBlendMode::Multiply),
            )
            .with_layer(
                MaterialLayer::new(
                    "Venous Blood Undertone",
                    LayerSurface::solid(venous_blood, 0.42, 0.0),
                    SmartMask::SubsurfaceThin {
                        max_thickness: 0.48,
                        softness: 0.35,
                    },
                )
                .with_opacity(0.58),
            )
            .with_layer(
                MaterialLayer::new(
                    "Bleached Bone Ridge Wear",
                    LayerSurface::solid(bleached_bone, 0.40, 0.02).with_height(0.14),
                    SmartMask::ChamferWear {
                        curvature_threshold: 0.57,
                        sharpness: 4.0,
                        scratch_scale: 14.0,
                        scratch_contrast: 0.42,
                        seed: 947,
                    },
                )
                .with_opacity(0.76),
            )
    }

    /// Creature flesh with cavity grime, dried blood in low folds, and bone
    /// showing on worn ridges. Existing [`Self::ossified_brute_flesh`] is unchanged.
    pub fn creature_flesh(
        flesh: LinearRgb,
        cavity_dirt: LinearRgb,
        dried_blood: LinearRgb,
        exposed_bone: LinearRgb,
    ) -> Self {
        let blood_mask = SmartMask::Cavity {
            ao_weight: 0.62,
            curvature_weight: 0.78,
            contrast: 1.72,
        }
        .multiply(
            SmartMask::HeightGradient {
                from_y: 1.55,
                to_y: 0.05,
            }
            .levels(0.18, 1.0, 0.85),
        )
        .breakup(10.0, 0.48, 1201);

        Self::new("Creature Flesh")
            .with_bump_strength(2.1)
            .with_patina_strength(0.90)
            .with_layer(MaterialLayer::new(
                "Base Flesh",
                LayerSurface::solid(flesh, 0.50, 0.0)
                    .with_height(0.12)
                    .with_variation(0.14, 13.0, 1103),
                SmartMask::Full,
            ))
            .with_layer(
                MaterialLayer::new(
                    "Cavity Grime",
                    LayerSurface::solid(cavity_dirt, 0.88, 0.0).with_height(-0.22),
                    SmartMask::Cavity {
                        ao_weight: 0.72,
                        curvature_weight: 0.62,
                        contrast: 1.70,
                    }
                    .breakup(11.0, 0.38, 1117),
                )
                .with_opacity(0.90)
                .with_blend_mode(StackBlendMode::Multiply),
            )
            .with_layer(
                MaterialLayer::new(
                    "Dried Blood",
                    LayerSurface::solid(dried_blood, 0.38, 0.0).with_height(-0.06),
                    blood_mask,
                )
                .with_opacity(0.88),
            )
            .with_layer(
                MaterialLayer::new(
                    "Edge-Worn Bone",
                    LayerSurface::solid(exposed_bone, 0.42, 0.02).with_height(0.12),
                    SmartMask::Convexity {
                        threshold: 0.58,
                        sharpness: 5.0,
                    }
                    .breakup(13.0, 0.30, 1129),
                )
                .with_opacity(0.74),
            )
            .with_layer(
                MaterialLayer::new(
                    "Wet Sheen In Folds",
                    LayerSurface::solid(
                        LinearRgb::new(flesh.r * 0.72, flesh.g * 0.55, flesh.b * 0.52),
                        0.22,
                        0.0,
                    ),
                    SmartMask::Concavity {
                        threshold: 0.46,
                        sharpness: 5.5,
                    }
                    .multiply(SmartMask::Streaks {
                        scale: 7.0,
                        stretch: 5.0,
                        seed: 1151,
                    }),
                )
                .with_opacity(0.28),
            )
    }

    /// Dark chain iron with cavity rust, drip streaks, and worn convex links.
    pub fn rusty_chain_metal(iron: LinearRgb, rust: LinearRgb, worn_edge: LinearRgb) -> Self {
        Self::new("Rusty Chain Metal")
            .with_bump_strength(1.35)
            .with_patina_strength(0.82)
            .with_layer(MaterialLayer::new(
                "Chain Iron",
                LayerSurface::solid(iron, 0.36, 0.96).with_variation(0.10, 16.0, 1301),
                SmartMask::Full,
            ))
            .with_layer(
                MaterialLayer::new(
                    "Cavity Rust",
                    LayerSurface::solid(rust, 0.86, 0.08).with_height(-0.18),
                    SmartMask::Cavity {
                        ao_weight: 0.80,
                        curvature_weight: 0.50,
                        contrast: 1.45,
                    }
                    .plus(SmartMask::Streaks {
                        scale: 10.0,
                        stretch: 6.5,
                        seed: 1313,
                    })
                    .breakup(8.0, 0.40, 1321),
                )
                .with_opacity(0.90)
                .with_blend_mode(StackBlendMode::Normal),
            )
            .with_layer(
                MaterialLayer::new(
                    "Worn Link Edges",
                    LayerSurface::solid(worn_edge, 0.22, 0.96).with_height(0.10),
                    SmartMask::Convexity {
                        threshold: 0.56,
                        sharpness: 8.0,
                    }
                    .breakup(12.0, 0.35, 1331),
                )
                .with_opacity(0.70),
            )
    }
}

enum MaskField {
    Constant(f32),
    Buffer(Vec<f32>),
}

fn eval_smart_mask_field(
    mask: &SmartMask,
    width: u32,
    height: u32,
    geometry: &GeometryMasks,
) -> Result<MaskField, String> {
    match mask {
        SmartMask::Full => Ok(MaskField::Constant(1.0)),
        SmartMask::Uniform(v) => Ok(MaskField::Constant(clamp_finite(*v, 0.0, 1.0, 0.0))),
        _ => {
            let mut g = MaterialGraph::new();
            let base_color = g.add(MatNode::Constant(0.0));
            let mask_node = lower_smart_mask(&mut g, mask);
            let out = g.add(MatNode::PbrOutput {
                base_color,
                metallic: None,
                roughness: None,
                height: Some(mask_node),
                normal_strength: 0.0,
            });
            g.set_output(out);
            let baked = g
                .bake_with_geometry(width, height, geometry)
                .map_err(|err| err.to_string())?;
            Ok(MaskField::Buffer(baked.height_field))
        }
    }
}

fn eval_variation_field(
    surface: &LayerSurface,
    width: u32,
    height: u32,
    geometry: &GeometryMasks,
) -> Result<Option<Vec<f32>>, String> {
    let amp = clamp_finite(surface.color_variation, 0.0, 1.0, 0.0);
    if amp <= 0.0 {
        return Ok(None);
    }

    let mut g = MaterialGraph::new();
    let base_color = g.add(MatNode::Constant(0.0));
    let noise = g.add(MatNode::TriplanarNoise {
        scale: finite_or(surface.variation_scale, 8.0).max(1e-4),
        blend_sharpness: 4.0,
        octaves: 3,
        seed: surface.variation_seed,
    });
    let out = g.add(MatNode::PbrOutput {
        base_color,
        metallic: None,
        roughness: None,
        height: Some(noise),
        normal_strength: 0.0,
    });
    g.set_output(out);
    let baked = g
        .bake_with_geometry(width, height, geometry)
        .map_err(|err| err.to_string())?;
    Ok(Some(baked.height_field))
}

fn lower_surface_color(g: &mut MaterialGraph, surface: &LayerSurface) -> MatNodeId {
    let col = g.add(MatNode::ColorConst(surface.base_color.to_color()));
    let amp = clamp_finite(surface.color_variation, 0.0, 1.0, 0.0);
    if amp <= 0.0 {
        return col;
    }

    let noise = g.add(MatNode::TriplanarNoise {
        scale: finite_or(surface.variation_scale, 8.0).max(1e-4),
        blend_sharpness: 4.0,
        octaves: 3,
        seed: surface.variation_seed,
    });
    let scale = g.add(MatNode::RemapRange {
        input: noise,
        in_min: 0.0,
        in_max: 1.0,
        out_min: (1.0 - amp).max(0.0),
        out_max: 1.0 + amp,
        clamp: true,
    });
    let modulated = g.add(MatNode::Multiply(col, scale));
    g.add(MatNode::Clamp {
        input: modulated,
        min: 0.0,
        max: 1.0,
    })
}

/// Lowers any [`SmartMask`] expression into a [`MaterialGraph`] node whose
/// output is guaranteed to be `[m, m, m, 1.0]` with `m in [0.0, 1.0]` and
/// opaque alpha `1.0` so downstream combinators (`Invert`, `Multiply`, `Max`,
/// `LayerBlend`) behave consistently.
fn lower_smart_mask(g: &mut MaterialGraph, mask: &SmartMask) -> MatNodeId {
    match mask {
        SmartMask::Full => g.add(MatNode::Constant(1.0)),
        SmartMask::Uniform(value) => g.add(MatNode::Constant(clamp_finite(*value, 0.0, 1.0, 0.0))),
        SmartMask::ChamferWear {
            curvature_threshold,
            sharpness,
            scratch_scale,
            scratch_contrast,
            seed,
        } => {
            let convex = g.add(MatNode::ConvexEdge {
                threshold: *curvature_threshold,
                sharpness: *sharpness,
            });
            let contrast = clamp_finite(*scratch_contrast, 0.0, 1.0, 0.5);
            if contrast <= 1e-6 {
                return convex;
            }
            let noise = g.add(MatNode::TriplanarNoise {
                scale: finite_or(*scratch_scale, 8.0).max(1e-4),
                blend_sharpness: 4.0,
                octaves: 4,
                seed: *seed,
            });
            let scratch_mod = g.add(MatNode::RemapRange {
                input: noise,
                in_min: 0.2,
                in_max: 0.8,
                out_min: (1.0 - contrast * 0.65).clamp(0.0, 1.0),
                out_max: 1.0,
                clamp: true,
            });
            g.add(MatNode::Multiply(convex, scratch_mod))
        }
        SmartMask::ChippedPaint {
            curvature_threshold,
            sharpness,
            chip_scale,
            chip_threshold,
            seed,
        } => {
            let convex = g.add(MatNode::ConvexEdge {
                threshold: *curvature_threshold,
                sharpness: *sharpness,
            });
            let scale = finite_or(*chip_scale, 8.0).max(1e-4);
            let cells = g.add(MatNode::Voronoi {
                uv: None,
                scale,
                jitter: 0.85,
                seed: *seed,
                edge_distance: false,
            });
            let breakup = g.add(MatNode::TriplanarNoise {
                scale: (scale * 0.65).max(1e-4),
                blend_sharpness: 4.0,
                octaves: 3,
                seed: seed.wrapping_add(17),
            });
            let mix_factor = g.add(MatNode::Constant(0.35));
            let combined = g.add(MatNode::Mix {
                a: cells,
                b: breakup,
                factor: mix_factor,
            });
            let thresh = clamp_finite(*chip_threshold, 0.0, 1.0, 0.45);
            let edge0 = (thresh - 0.03).clamp(0.0, 0.99);
            let edge1 = (thresh + 0.03).clamp(edge0 + 1e-4, 1.0);
            let flakes = g.add(MatNode::Smoothstep {
                input: combined,
                edge0,
                edge1,
            });
            g.add(MatNode::Multiply(convex, flakes))
        }
        SmartMask::RecessGrime {
            ao_weight,
            curvature_weight,
            contrast,
            breakup_scale,
            seed,
        } => {
            let cavity = g.add(MatNode::CavityMask {
                ao_weight: *ao_weight,
                curvature_weight: *curvature_weight,
                contrast: *contrast,
            });
            let noise = g.add(MatNode::TriplanarNoise {
                scale: finite_or(*breakup_scale, 6.0).max(1e-4),
                blend_sharpness: 4.0,
                octaves: 3,
                seed: *seed,
            });
            let breakup = g.add(MatNode::RemapRange {
                input: noise,
                in_min: 0.0,
                in_max: 1.0,
                out_min: 0.65,
                out_max: 1.0,
                clamp: true,
            });
            g.add(MatNode::Multiply(cavity, breakup))
        }
        SmartMask::TopDust {
            normal_threshold,
            sharpness,
            breakup_scale,
            seed,
        } => {
            let upward = g.add(MatNode::UpwardMask {
                threshold: *normal_threshold,
                sharpness: *sharpness,
            });
            let noise = g.add(MatNode::TriplanarNoise {
                scale: finite_or(*breakup_scale, 6.0).max(1e-4),
                blend_sharpness: 4.0,
                octaves: 3,
                seed: *seed,
            });
            let breakup = g.add(MatNode::RemapRange {
                input: noise,
                in_min: 0.0,
                in_max: 1.0,
                out_min: 0.60,
                out_max: 1.0,
                clamp: true,
            });
            g.add(MatNode::Multiply(upward, breakup))
        }
        SmartMask::SubsurfaceThin {
            max_thickness,
            softness,
        } => {
            let max_t = clamp_finite(*max_thickness, 0.0, 1.0, 0.5);
            let soft = finite_or(*softness, 0.25).max(0.0);
            let in_min = (max_t - soft).max(0.0);
            let thickness = g.add(MatNode::Thickness);
            let remapped = g.add(MatNode::RemapRange {
                input: thickness,
                in_min,
                in_max: max_t,
                out_min: 1.0,
                out_max: 0.0,
                clamp: true,
            });
            g.add(MatNode::Smoothstep {
                input: remapped,
                edge0: 0.0,
                edge1: 1.0,
            })
        }
        SmartMask::TriplanarNoise {
            scale,
            blend_sharpness,
            octaves,
            seed,
        } => g.add(MatNode::TriplanarNoise {
            scale: *scale,
            blend_sharpness: *blend_sharpness,
            octaves: *octaves,
            seed: *seed,
        }),
        SmartMask::FabricWeave {
            warp_scale,
            weft_scale,
            thread_contrast,
        } => g.add(MatNode::FabricWeave {
            uv: None,
            warp_scale: *warp_scale,
            weft_scale: *weft_scale,
            thread_contrast: *thread_contrast,
        }),
        SmartMask::Decal {
            center,
            size,
            rotation_rad,
            edge_hardness,
        } => {
            let raw = g.add(MatNode::Decal {
                uv: None,
                center: *center,
                size: *size,
                rotation_rad: *rotation_rad,
                color: Color::WHITE,
                edge_hardness: *edge_hardness,
            });
            // Gradient copies channel 0 into [m, m, m, 1.0] (preserving [0, 1]
            // without wrapping) so alpha is strictly 1.0 for Invert/Max.
            g.add(MatNode::Gradient {
                uv: Some(raw),
                vertical: false,
            })
        }
        SmartMask::HeightBand {
            min_y,
            max_y,
            softness,
        } => {
            let a = finite_or(*min_y, 0.0);
            let b = finite_or(*max_y, 1.0);
            let (lo_y, hi_y) = if a <= b { (a, b) } else { (b, a) };
            let soft = finite_or(*softness, 0.0).max(0.0);

            let pos = g.add(MatNode::WorldPosition);

            // Remap clamps Y into [0, 1]; vertical Gradient extracts the Y
            // (green) channel into scalar [g, g, g, 1.0] without wrapping.
            let lo_remap = g.add(MatNode::RemapRange {
                input: pos,
                in_min: lo_y - soft,
                in_max: lo_y,
                out_min: 0.0,
                out_max: 1.0,
                clamp: true,
            });
            let lo_scalar = g.add(MatNode::Gradient {
                uv: Some(lo_remap),
                vertical: true,
            });
            let lo_mask = g.add(MatNode::Smoothstep {
                input: lo_scalar,
                edge0: 0.0,
                edge1: 1.0,
            });

            let (hi_in_min, hi_in_max) = if soft <= 1e-6 {
                (hi_y + 1e-6, hi_y + 1e-6)
            } else {
                (hi_y, hi_y + soft)
            };
            let hi_remap = g.add(MatNode::RemapRange {
                input: pos,
                in_min: hi_in_min,
                in_max: hi_in_max,
                out_min: 1.0,
                out_max: 0.0,
                clamp: true,
            });
            let hi_scalar = g.add(MatNode::Gradient {
                uv: Some(hi_remap),
                vertical: true,
            });
            let hi_mask = g.add(MatNode::Smoothstep {
                input: hi_scalar,
                edge0: 0.0,
                edge1: 1.0,
            });

            g.add(MatNode::Multiply(lo_mask, hi_mask))
        }
        SmartMask::Invert(inner) => {
            let inner_id = lower_smart_mask(g, inner);
            let inv = g.add(MatNode::Invert(inner_id));
            g.add(MatNode::Clamp {
                input: inv,
                min: 0.0,
                max: 1.0,
            })
        }
        SmartMask::Multiply(a, b) => {
            let a_id = lower_smart_mask(g, a);
            let b_id = lower_smart_mask(g, b);
            g.add(MatNode::Multiply(a_id, b_id))
        }
        SmartMask::Max(a, b) => {
            let a_id = lower_smart_mask(g, a);
            let b_id = lower_smart_mask(g, b);
            let one = g.add(MatNode::Constant(1.0));
            g.add(MatNode::LayerBlend {
                base: a_id,
                top: b_id,
                mask: one,
                opacity: 1.0,
                mode: MaterialLayerBlendMode::Lighten,
            })
        }
        SmartMask::Cavity {
            ao_weight,
            curvature_weight,
            contrast,
        } => g.add(MatNode::CavityMask {
            ao_weight: *ao_weight,
            curvature_weight: *curvature_weight,
            contrast: *contrast,
        }),
        SmartMask::Convexity {
            threshold,
            sharpness,
        } => g.add(MatNode::ConvexEdge {
            threshold: *threshold,
            sharpness: *sharpness,
        }),
        SmartMask::Concavity {
            threshold,
            sharpness,
        } => {
            let curv = g.add(MatNode::Curvature);
            let thresh = clamp_finite(*threshold, 0.0, 1.0, 0.45);
            let sharp = finite_or(*sharpness, 6.0).max(0.1);
            let width = (1.0 / sharp).clamp(0.01, 0.5);
            let remapped = g.add(MatNode::RemapRange {
                input: curv,
                in_min: (thresh - width).max(0.0),
                in_max: thresh,
                out_min: 1.0,
                out_max: 0.0,
                clamp: true,
            });
            g.add(MatNode::Smoothstep {
                input: remapped,
                edge0: 0.0,
                edge1: 1.0,
            })
        }
        SmartMask::Occlusion { contrast } => {
            let ao = g.add(MatNode::AmbientOcclusion);
            let inv = g.add(MatNode::Invert(ao));
            g.add(MatNode::Power {
                input: inv,
                exponent: finite_or(*contrast, 1.0).max(1e-3),
            })
        }
        SmartMask::HeightGradient { from_y, to_y } => {
            let a = finite_or(*from_y, 0.0);
            let b = finite_or(*to_y, 1.0);
            let pos = g.add(MatNode::WorldPosition);
            let remapped = g.add(MatNode::RemapRange {
                input: pos,
                in_min: a,
                in_max: if (b - a).abs() <= 1e-6 { a + 1e-4 } else { b },
                out_min: 0.0,
                out_max: 1.0,
                clamp: true,
            });
            g.add(MatNode::Gradient {
                uv: Some(remapped),
                vertical: true,
            })
        }
        SmartMask::Voronoi {
            scale,
            jitter,
            edges,
            seed,
        } => g.add(MatNode::Voronoi {
            uv: None,
            scale: finite_or(*scale, 8.0).max(1e-4),
            jitter: clamp_finite(*jitter, 0.0, 1.0, 0.85),
            seed: *seed,
            edge_distance: *edges,
        }),
        SmartMask::Streaks {
            scale,
            stretch,
            seed,
        } => g.add(MatNode::WorldStreaks {
            scale: finite_or(*scale, 8.0).max(1e-4),
            stretch: finite_or(*stretch, 4.0).max(1.0),
            octaves: 4,
            seed: *seed,
        }),
        SmartMask::Add(a, b) => {
            let a_id = lower_smart_mask(g, a);
            let b_id = lower_smart_mask(g, b);
            let sum = g.add(MatNode::Add(a_id, b_id));
            g.add(MatNode::Clamp {
                input: sum,
                min: 0.0,
                max: 1.0,
            })
        }
        SmartMask::Subtract(a, b) => {
            let a_id = lower_smart_mask(g, a);
            let b_id = lower_smart_mask(g, b);
            let inv_b = g.add(MatNode::Invert(b_id));
            g.add(MatNode::Multiply(a_id, inv_b))
        }
        SmartMask::Min(a, b) => {
            let a_id = lower_smart_mask(g, a);
            let b_id = lower_smart_mask(g, b);
            let one = g.add(MatNode::Constant(1.0));
            g.add(MatNode::LayerBlend {
                base: a_id,
                top: b_id,
                mask: one,
                opacity: 1.0,
                mode: MaterialLayerBlendMode::Darken,
            })
        }
        SmartMask::Levels {
            input,
            low,
            high,
            gamma,
        } => {
            let inner = lower_smart_mask(g, input);
            let lo = finite_or(*low, 0.0);
            let hi = finite_or(*high, 1.0);
            let remapped = g.add(MatNode::RemapRange {
                input: inner,
                in_min: lo,
                in_max: if (hi - lo).abs() <= 1e-6 {
                    lo + 1e-4
                } else {
                    hi
                },
                out_min: 0.0,
                out_max: 1.0,
                clamp: true,
            });
            g.add(MatNode::Power {
                input: remapped,
                exponent: finite_or(*gamma, 1.0).max(1e-3),
            })
        }
        SmartMask::Breakup {
            input,
            scale,
            amount,
            seed,
        } => {
            let inner = lower_smart_mask(g, input);
            let amt = clamp_finite(*amount, 0.0, 1.0, 0.45);
            if amt <= 1e-6 {
                return inner;
            }
            let noise = g.add(MatNode::TriplanarNoise {
                scale: finite_or(*scale, 8.0).max(1e-4),
                blend_sharpness: 4.0,
                octaves: 3,
                seed: *seed,
            });
            let breakup = g.add(MatNode::RemapRange {
                input: noise,
                in_min: 0.0,
                in_max: 1.0,
                out_min: (1.0 - amt).clamp(0.0, 1.0),
                out_max: 1.0,
                clamp: true,
            });
            g.add(MatNode::Multiply(inner, breakup))
        }
    }
}

#[inline]
fn blend_channel(base_raw: f32, top_raw: f32, factor: f32, mode: StackBlendMode) -> f32 {
    let b = finite_or(base_raw, 0.0);
    let t = finite_or(top_raw, 0.0);
    let mixed = match mode {
        StackBlendMode::Normal => t,
        StackBlendMode::Multiply => b * t,
        StackBlendMode::Screen => 1.0 - (1.0 - b.clamp(0.0, 1.0)) * (1.0 - t.clamp(0.0, 1.0)),
        StackBlendMode::Overlay => {
            let bc = b.clamp(0.0, 1.0);
            let tc = t.clamp(0.0, 1.0);
            if bc < 0.5 {
                2.0 * bc * tc
            } else {
                1.0 - 2.0 * (1.0 - bc) * (1.0 - tc)
            }
        }
        StackBlendMode::Add => (b + t).clamp(0.0, 1.0),
        StackBlendMode::Darken => b.min(t),
        StackBlendMode::Lighten => b.max(t),
    };
    b + (mixed - b) * factor
}

#[inline]
fn sanitize_bump_strength(bump_strength: f32) -> f32 {
    if bump_strength.is_finite() {
        bump_strength.max(0.0)
    } else {
        1.0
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

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel_rgb(maps: &BakedPbrMaps, x: u32, y: u32) -> [f32; 3] {
        let idx = ((y * maps.width + x) as usize) * 4;
        [
            maps.albedo_rgba8[idx] as f32 / 255.0,
            maps.albedo_rgba8[idx + 1] as f32 / 255.0,
            maps.albedo_rgba8[idx + 2] as f32 / 255.0,
        ]
    }

    fn pixel_luma(maps: &BakedPbrMaps, x: u32, y: u32) -> f32 {
        let [r, g, b] = pixel_rgb(maps, x, y);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    fn pixel_roughness(maps: &BakedPbrMaps, x: u32, y: u32) -> f32 {
        let idx = ((y * maps.width + x) as usize) * 4;
        maps.metallic_roughness_rgba8[idx + 1] as f32 / 255.0
    }

    fn pixel_metallic(maps: &BakedPbrMaps, x: u32, y: u32) -> f32 {
        let idx = ((y * maps.width + x) as usize) * 4;
        maps.metallic_roughness_rgba8[idx + 2] as f32 / 255.0
    }

    #[test]
    fn worn_robot_armor_responds_to_chamfers_and_recesses() {
        let stack = MaterialStack::worn_robot_armor(
            LinearRgb::new(0.28, 0.42, 0.56),
            LinearRgb::new(0.78, 0.80, 0.84),
            LinearRgb::new(0.46, 0.18, 0.07),
            LinearRgb::new(0.08, 0.07, 0.06),
            LinearRgb::new(0.92, 0.72, 0.14),
        );

        let graph = stack
            .compile_to_material_graph()
            .expect("worn_robot_armor must compile into a valid MaterialGraph");
        graph
            .validate()
            .expect("compiled MaterialGraph must pass validation");

        // 24x8 grid split into three vertical zones:
        //   x in 0..8   -> flat painted panel (curvature = 0.50, ao = 0.98)
        //   x in 8..16  -> convex chamfer edge (curvature = 0.92, ao = 0.98)
        //   x in 16..24 -> concave AO recess (curvature = 0.15, ao = 0.12)
        let (w, h) = (24u32, 8u32);
        let mut masks = GeometryMasks::flat(w, h);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let idx = y * w as usize + x;
                if x < 8 {
                    masks.curvature[idx] = 0.50;
                    masks.ambient_occlusion[idx] = 0.98;
                } else if x < 16 {
                    masks.curvature[idx] = 0.92;
                    masks.ambient_occlusion[idx] = 0.98;
                } else {
                    masks.curvature[idx] = 0.15;
                    masks.ambient_occlusion[idx] = 0.12;
                }
            }
        }

        let baked = stack
            .bake(w, h, &masks)
            .expect("worn_robot_armor must bake cleanly");

        let avg = |x_range: std::ops::Range<u32>, f: fn(&BakedPbrMaps, u32, u32) -> f32| -> f32 {
            let mut sum = 0.0;
            let mut count = 0;
            for y in 1..h - 1 {
                for x in x_range.clone() {
                    sum += f(&baked, x, y);
                    count += 1;
                }
            }
            sum / count as f32
        };

        let flat_metal = avg(1..7, pixel_metallic);
        let chamfer_metal = avg(9..15, pixel_metallic);
        let flat_rough = avg(1..7, pixel_roughness);
        let chamfer_rough = avg(9..15, pixel_roughness);
        let recess_rough = avg(17..23, pixel_roughness);
        let flat_luma = avg(1..7, pixel_luma);
        let recess_luma = avg(17..23, pixel_luma);

        assert!(
            chamfer_metal > flat_metal + 0.45,
            "chamfer pixels must expose bare metal: chamfer={chamfer_metal:.3}, flat={flat_metal:.3}"
        );
        assert!(
            chamfer_rough < flat_rough - 0.12,
            "chamfer steel must be smoother than painted armor: chamfer={chamfer_rough:.3}, flat={flat_rough:.3}"
        );
        assert!(
            recess_rough > flat_rough + 0.30,
            "recess grime must be much rougher than flat paint: recess={recess_rough:.3}, flat={flat_rough:.3}"
        );
        assert!(
            recess_luma < flat_luma - 0.12,
            "recess grime must darken concave cavities: recess={recess_luma:.3}, flat={flat_luma:.3}"
        );

        let normals = baked.bake_normal_map();
        assert_eq!(normals.len(), (w * h * 4) as usize);
    }

    #[test]
    fn organic_creature_hide_warms_thin_membranes_and_darkens_crevices() {
        let stack = MaterialStack::organic_creature_hide(
            LinearRgb::new(0.42, 0.46, 0.40),
            LinearRgb::new(0.10, 0.09, 0.08),
            LinearRgb::new(0.92, 0.34, 0.20),
            LinearRgb::new(0.68, 0.70, 0.62),
        );

        // 24x8 grid split into three zones:
        //   x in 0..8   -> neutral thick hide (ao = 0.98, curvature = 0.50, thickness = 0.95)
        //   x in 8..16  -> thin membrane (ao = 0.98, curvature = 0.50, thickness = 0.10)
        //   x in 16..24 -> occluded crevice (ao = 0.15, curvature = 0.22, thickness = 0.95)
        let (w, h) = (24u32, 8u32);
        let mut masks = GeometryMasks::flat(w, h);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let idx = y * w as usize + x;
                if x < 8 {
                    masks.ambient_occlusion[idx] = 0.98;
                    masks.curvature[idx] = 0.50;
                    masks.thickness[idx] = 0.95;
                } else if x < 16 {
                    masks.ambient_occlusion[idx] = 0.98;
                    masks.curvature[idx] = 0.50;
                    masks.thickness[idx] = 0.10;
                } else {
                    masks.ambient_occlusion[idx] = 0.15;
                    masks.curvature[idx] = 0.22;
                    masks.thickness[idx] = 0.95;
                }
            }
        }

        let baked = stack
            .bake(w, h, &masks)
            .expect("organic_creature_hide must bake cleanly");

        let avg_rgb = |x_range: std::ops::Range<u32>| -> [f32; 3] {
            let mut sum = [0.0f32; 3];
            let mut count = 0;
            for y in 1..h - 1 {
                for x in x_range.clone() {
                    let c = pixel_rgb(&baked, x, y);
                    sum[0] += c[0];
                    sum[1] += c[1];
                    sum[2] += c[2];
                    count += 1;
                }
            }
            let inv = 1.0 / count as f32;
            [sum[0] * inv, sum[1] * inv, sum[2] * inv]
        };

        let thick = avg_rgb(1..7);
        let thin = avg_rgb(9..15);
        let crevice = avg_rgb(17..23);

        // Warmth measured as red dominance over blue.
        let thick_warmth = thick[0] - thick[2];
        let thin_warmth = thin[0] - thin[2];
        assert!(
            thin[0] > thick[0] + 0.25 && thin_warmth > thick_warmth + 0.35,
            "thin membrane pixels must receive warm subsurface tint: thin={thin:?}, thick={thick:?}"
        );

        let thick_luma = 0.2126 * thick[0] + 0.7152 * thick[1] + 0.0722 * thick[2];
        let crevice_luma = 0.2126 * crevice[0] + 0.7152 * crevice[1] + 0.0722 * crevice[2];
        assert!(
            crevice_luma < thick_luma - 0.18,
            "occluded crevices must darken significantly: crevice={crevice_luma:.3}, thick={thick_luma:.3}"
        );
    }

    #[test]
    fn tactical_woven_cloth_produces_weave_variation_and_height_band_mud() {
        let stack = MaterialStack::tactical_woven_cloth(
            LinearRgb::new(0.45, 0.50, 0.38),
            LinearRgb::new(0.65, 0.68, 0.56),
            LinearRgb::new(0.16, 0.11, 0.06),
        );

        // 32x32 grid where top half (y < 16) sits high at world_position.y = 1.4
        // (clean woven cloth) and bottom half (y >= 16) sits low at
        // world_position.y = 0.08 (mud splash zone).
        let (w, h) = (32u32, 32u32);
        let mut masks = GeometryMasks::flat(w, h);
        for y in 0..h as usize {
            let world_y = if y < 16 { 1.4 } else { 0.08 };
            for x in 0..w as usize {
                let idx = y * w as usize + x;
                masks.world_position[idx] = [x as f32 / w as f32, world_y, y as f32 / h as f32];
            }
        }

        let baked = stack
            .bake(w, h, &masks)
            .expect("tactical_woven_cloth must bake cleanly");

        // Verify spatial warp/weft weave variation in the clean upper cloth zone.
        let mut h_min = f32::MAX;
        let mut h_max = f32::MIN;
        let mut high_luma_sum = 0.0f32;
        let mut high_count = 0usize;
        for y in 2..14 {
            for x in 2..w - 2 {
                let hv = baked.height_field[(y * w + x) as usize];
                h_min = h_min.min(hv);
                h_max = h_max.max(hv);
                high_luma_sum += pixel_luma(&baked, x, y);
                high_count += 1;
            }
        }
        assert!(
            h_max - h_min > 0.10,
            "woven cloth must exhibit pronounced warp/weft height relief: min={h_min:.3}, max={h_max:.3}"
        );

        // Verify mud splash covers the low world_position.y zone.
        let mut low_luma_sum = 0.0f32;
        let mut low_rough_sum = 0.0f32;
        let mut high_rough_sum = 0.0f32;
        let mut low_count = 0usize;
        for y in 18..30 {
            for x in 2..w - 2 {
                low_luma_sum += pixel_luma(&baked, x, y);
                low_rough_sum += pixel_roughness(&baked, x, y);
                low_count += 1;
            }
        }
        for y in 2..14 {
            for x in 2..w - 2 {
                high_rough_sum += pixel_roughness(&baked, x, y);
            }
        }

        let high_luma = high_luma_sum / high_count as f32;
        let low_luma = low_luma_sum / low_count as f32;
        let high_rough = high_rough_sum / high_count as f32;
        let low_rough = low_rough_sum / low_count as f32;

        assert!(
            low_luma < high_luma - 0.18,
            "low world_position.y pixels must receive dark mud splash: low={low_luma:.3}, high={high_luma:.3}"
        );
        assert!(
            low_rough > high_rough + 0.05,
            "muddy lower cloth must be rougher than clean upper cloth: low={low_rough:.3}, high={high_rough:.3}"
        );
    }

    #[test]
    fn custom_mask_bitmap_restricts_layer_and_respects_enabled_and_opacity() {
        let (w, h) = (8u32, 8u32);
        let masks = GeometryMasks::flat(w, h);

        // Paint only the right half (x >= 4) of the custom mask bitmap.
        let mut bitmap_vals = vec![0.0f32; (w * h) as usize];
        for y in 0..h as usize {
            for x in 4..w as usize {
                bitmap_vals[y * w as usize + x] = 1.0;
            }
        }
        let bitmap = CustomMaskBitmap::new(w, h, bitmap_vals).expect("valid bitmap dimensions");

        let mut stack = MaterialStack::new("Custom Painted Mask Test")
            .with_layer(MaterialLayer::new(
                "Base Blue",
                LayerSurface::solid(LinearRgb::new(0.10, 0.20, 0.80), 0.50, 0.0),
                SmartMask::Full,
            ))
            .with_layer(
                MaterialLayer::new(
                    "Painted Gold Stripe",
                    LayerSurface::solid(LinearRgb::new(0.95, 0.80, 0.15), 0.18, 0.92)
                        .with_height(0.40),
                    SmartMask::Full,
                )
                .with_custom_mask(bitmap),
            );

        let baked = stack
            .bake(w, h, &masks)
            .expect("custom mask bake must succeed");

        // Left half (unpainted) must remain pure base blue.
        let left_rgb = pixel_rgb(&baked, 1, 4);
        let right_rgb = pixel_rgb(&baked, 6, 4);
        assert!(
            left_rgb[2] > 0.75 && left_rgb[0] < 0.15,
            "unpainted left half must keep base blue: {left_rgb:?}"
        );
        assert!(
            right_rgb[0] > 0.90 && right_rgb[2] < 0.20,
            "painted right half must show gold layer: {right_rgb:?}"
        );
        assert!(pixel_metallic(&baked, 1, 4) < 0.05);
        assert!(pixel_metallic(&baked, 6, 4) > 0.88);

        // Disabling the top layer must restore the base across the whole surface.
        stack
            .set_layer_enabled(1, false)
            .expect("layer index 1 exists");
        let disabled = stack
            .bake(w, h, &masks)
            .expect("disabled layer bake must succeed");
        assert_eq!(pixel_rgb(&disabled, 6, 4), pixel_rgb(&disabled, 1, 4));
        assert!(pixel_metallic(&disabled, 6, 4) < 0.05);

        // Re-enabling with opacity = 0.0 must also leave the base untouched.
        stack
            .set_layer_enabled(1, true)
            .expect("layer index 1 exists");
        stack
            .set_layer_opacity(1, 0.0)
            .expect("layer index 1 exists");
        let zero_opacity = stack
            .bake(w, h, &masks)
            .expect("zero opacity bake must succeed");
        assert_eq!(
            pixel_rgb(&zero_opacity, 6, 4),
            pixel_rgb(&zero_opacity, 1, 4)
        );
        assert!(pixel_metallic(&zero_opacity, 6, 4) < 0.05);
    }

    #[test]
    fn custom_mask_uniform_one_matches_procedural_graph_parity() {
        let (w, h) = (16u32, 16u32);
        let mut masks = GeometryMasks::flat(w, h);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let idx = y * w as usize + x;
                masks.curvature[idx] = if x > 8 { 0.85 } else { 0.35 };
                masks.ambient_occlusion[idx] = if y > 8 { 0.20 } else { 0.95 };
            }
        }

        let proc_stack = MaterialStack::worn_robot_armor(
            LinearRgb::new(0.25, 0.38, 0.50),
            LinearRgb::new(0.80, 0.82, 0.85),
            LinearRgb::new(0.50, 0.20, 0.08),
            LinearRgb::new(0.10, 0.09, 0.08),
            LinearRgb::new(0.90, 0.70, 0.15),
        );
        let mut bitmap_stack = proc_stack.clone();
        bitmap_stack.layers[3].custom_mask = Some(CustomMaskBitmap::uniform(w, h, 1.0));

        let baked_proc = proc_stack.bake(w, h, &masks).expect("proc bake");
        let baked_bitmap = bitmap_stack.bake(w, h, &masks).expect("bitmap bake");

        assert_eq!(baked_proc.albedo_rgba8, baked_bitmap.albedo_rgba8);
        assert_eq!(
            baked_proc.metallic_roughness_rgba8,
            baked_bitmap.metallic_roughness_rgba8
        );
        for (a, b) in baked_proc
            .height_field
            .iter()
            .zip(baked_bitmap.height_field.iter())
        {
            assert!(
                (a - b).abs() < 1e-5,
                "height field parity mismatch: {a} vs {b}"
            );
        }
    }

    #[test]
    fn smart_mask_combinators_and_json_round_trip() {
        let (w, h) = (8u32, 8u32);
        let mut masks = GeometryMasks::flat(w, h);
        // Set up distinct quadrants:
        //   top-left  (x < 4, y < 4): convex edge, not upward
        //   top-right (x >= 4, y < 4): flat, upward normal
        //   bot-left  (x < 4, y >= 4): convex edge AND upward normal
        //   bot-right (x >= 4, y >= 4): flat, downward normal
        for y in 0..h as usize {
            for x in 0..w as usize {
                let idx = y * w as usize + x;
                masks.curvature[idx] = if x < 4 { 0.90 } else { 0.50 };
                masks.world_normal[idx] = if (x >= 4 && y < 4) || (x < 4 && y >= 4) {
                    [0.0, 1.0, 0.0]
                } else {
                    [0.0, -1.0, 0.0]
                };
            }
        }

        let left_convex = SmartMask::ChamferWear {
            curvature_threshold: 0.65,
            sharpness: 6.0,
            scratch_scale: 4.0,
            scratch_contrast: 0.0,
            seed: 1,
        };
        let upward = SmartMask::TopDust {
            normal_threshold: 0.5,
            sharpness: 6.0,
            breakup_scale: 4.0,
            seed: 2,
        };

        // Multiply: active ONLY in bot-left (convex AND upward).
        let mul_stack = MaterialStack::new("Multiply Test")
            .with_layer(MaterialLayer::new(
                "Black",
                LayerSurface::solid(LinearRgb::new(0.0, 0.0, 0.0), 0.5, 0.0),
                SmartMask::Full,
            ))
            .with_layer(MaterialLayer::new(
                "Mul",
                LayerSurface::solid(LinearRgb::new(1.0, 1.0, 1.0), 0.5, 0.0),
                left_convex.clone().multiply(upward.clone()),
            ));
        let mul_baked = mul_stack.bake(w, h, &masks).expect("mul bake");
        assert!(pixel_luma(&mul_baked, 1, 6) > 0.55);
        assert!(pixel_luma(&mul_baked, 1, 1) < 0.02);
        assert!(pixel_luma(&mul_baked, 6, 1) < 0.02);
        assert!(pixel_luma(&mul_baked, 6, 6) < 0.02);

        // Max: active in top-left, top-right, bot-left; inactive ONLY in bot-right.
        let max_stack = MaterialStack::new("Max Test")
            .with_layer(MaterialLayer::new(
                "Black",
                LayerSurface::solid(LinearRgb::new(0.0, 0.0, 0.0), 0.5, 0.0),
                SmartMask::Full,
            ))
            .with_layer(MaterialLayer::new(
                "Max",
                LayerSurface::solid(LinearRgb::new(1.0, 1.0, 1.0), 0.5, 0.0),
                left_convex.clone().max(upward.clone()),
            ));
        let max_baked = max_stack.bake(w, h, &masks).expect("max bake");
        assert!(pixel_luma(&max_baked, 1, 1) > 0.90);
        assert!(pixel_luma(&max_baked, 6, 1) > 0.55);
        assert!(pixel_luma(&max_baked, 1, 6) > 0.90);
        assert!(pixel_luma(&max_baked, 6, 6) < 0.02);

        // Invert(Max): active ONLY in bot-right!
        let inv_stack = MaterialStack::new("Invert Test")
            .with_layer(MaterialLayer::new(
                "Black",
                LayerSurface::solid(LinearRgb::new(0.0, 0.0, 0.0), 0.5, 0.0),
                SmartMask::Full,
            ))
            .with_layer(MaterialLayer::new(
                "Inv",
                LayerSurface::solid(LinearRgb::new(1.0, 1.0, 1.0), 0.5, 0.0),
                left_convex.max(upward).inverted(),
            ));
        let inv_baked = inv_stack.bake(w, h, &masks).expect("inv bake");
        assert!(pixel_luma(&inv_baked, 6, 6) > 0.98);
        assert!(pixel_luma(&inv_baked, 1, 1) < 0.05);

        // Verify JSON serialization round-trip preserves full stack fidelity,
        // including nested combinators, custom masks, and layer ordering.
        let mut full_stack = MaterialStack::worn_robot_armor(
            LinearRgb::new(0.28, 0.42, 0.56),
            LinearRgb::new(0.78, 0.80, 0.84),
            LinearRgb::new(0.46, 0.18, 0.07),
            LinearRgb::new(0.08, 0.07, 0.06),
            LinearRgb::new(0.92, 0.72, 0.14),
        );
        full_stack.push_layer(
            MaterialLayer::new(
                "Painted Accent",
                LayerSurface::solid(LinearRgb::new(0.85, 0.20, 0.20), 0.30, 0.10),
                SmartMask::Uniform(0.75),
            )
            .with_blend_mode(StackBlendMode::Overlay)
            .with_custom_mask(CustomMaskBitmap::uniform(4, 4, 0.5)),
        );
        full_stack
            .move_layer(full_stack.layers.len() - 1, 1)
            .expect("move_layer must succeed");
        assert_eq!(full_stack.layers[1].name, "Painted Accent");

        let json = serde_json::to_string_pretty(&full_stack).expect("serialize MaterialStack");
        let decoded: MaterialStack =
            serde_json::from_str(&json).expect("deserialize MaterialStack");
        assert_eq!(full_stack, decoded);
    }

    #[test]
    fn blend_modes_custom_bitmap_bilinear_and_edge_cases() {
        // LinearRgb <-> Color round-trip.
        let rgb = LinearRgb::new(0.25, 0.50, 0.75);
        assert_eq!(LinearRgb::from_color(rgb.to_color()), rgb);

        // CustomMaskBitmap validation & bilinear interpolation.
        assert!(CustomMaskBitmap::new(0, 4, vec![]).is_err());
        assert!(CustomMaskBitmap::new(2, 2, vec![0.0; 3]).is_err());
        let grad = CustomMaskBitmap::new(2, 1, vec![0.0, 1.0]).expect("2x1 bitmap");
        assert!((grad.sample_bilinear(0.25, 0.5) - 0.0).abs() < 1e-5);
        assert!((grad.sample_bilinear(0.75, 0.5) - 1.0).abs() < 1e-5);
        assert!((grad.sample_bilinear(0.5, 0.5) - 0.5).abs() < 1e-5);

        // Every StackBlendMode must match bit-for-bit between procedural and
        // custom-mask evaluation paths.
        let modes = [
            StackBlendMode::Normal,
            StackBlendMode::Multiply,
            StackBlendMode::Screen,
            StackBlendMode::Overlay,
            StackBlendMode::Add,
            StackBlendMode::Darken,
            StackBlendMode::Lighten,
        ];
        let masks = GeometryMasks::flat(4, 4);
        for mode in modes {
            assert_eq!(StackBlendMode::from(mode.to_material_blend_mode()), mode);
            let proc_stack = MaterialStack::new("Blend Parity")
                .with_layer(MaterialLayer::new(
                    "Base",
                    LayerSurface::solid(LinearRgb::new(0.30, 0.60, 0.80), 0.5, 0.1),
                    SmartMask::Full,
                ))
                .with_layer(
                    MaterialLayer::new(
                        "Top",
                        LayerSurface::solid(LinearRgb::new(0.70, 0.40, 0.50), 0.25, 0.7),
                        SmartMask::Uniform(0.8),
                    )
                    .with_opacity(0.65)
                    .with_blend_mode(mode),
                );
            let mut custom_stack = proc_stack.clone();
            custom_stack.layers[1].custom_mask = Some(CustomMaskBitmap::uniform(4, 4, 1.0));

            let a = proc_stack.bake(4, 4, &masks).expect("proc blend bake");
            let b = custom_stack.bake(4, 4, &masks).expect("custom blend bake");
            assert_eq!(
                a.albedo_rgba8, b.albedo_rgba8,
                "albedo mismatch for blend mode {mode:?}"
            );
            assert_eq!(
                a.metallic_roughness_rgba8, b.metallic_roughness_rgba8,
                "metallic_roughness mismatch for blend mode {mode:?}"
            );
        }

        // Decal and Invert(Decal) combined with Max must preserve opaque alpha.
        let decal_inv = SmartMask::Decal {
            center: [0.5, 0.5],
            size: [0.4, 0.4],
            rotation_rad: 0.0,
            edge_hardness: 1.0,
        }
        .inverted();
        let decal_stack = MaterialStack::new("Inverted Decal")
            .with_layer(MaterialLayer::new(
                "Black",
                LayerSurface::solid(LinearRgb::new(0.0, 0.0, 0.0), 0.5, 0.0),
                SmartMask::Full,
            ))
            .with_layer(MaterialLayer::new(
                "Outside White",
                LayerSurface::solid(LinearRgb::new(1.0, 1.0, 1.0), 0.5, 0.0),
                SmartMask::Uniform(0.0).max(decal_inv),
            ));
        let decal_baked = decal_stack.bake(8, 8, &GeometryMasks::flat(8, 8)).unwrap();
        assert!(pixel_luma(&decal_baked, 4, 4) < 0.05);
        assert!(pixel_luma(&decal_baked, 0, 0) > 0.95);

        // Empty stack bakes to valid neutral maps; zero dimensions return Err.
        let mut empty = MaterialStack::new("Empty");
        assert!(empty.set_layer_enabled(0, false).is_err());
        assert!(empty.set_layer_opacity(0, 0.5).is_err());
        assert!(empty.move_layer(0, 0).is_err());
        assert!(empty.bake(4, 4, &masks).is_ok());
        assert!(empty.bake(0, 4, &masks).is_err());
    }

    #[test]
    fn patina_strength_scales_finish_layers_and_wave4_presets_respond_to_geometry() {
        let mut masks = GeometryMasks::flat(8, 8);
        // Top-left (0, 0): flat panel; (4, 0): sharp convex chamfer; (0, 4): occluded concave recess.
        masks.curvature[4] = 0.92;
        masks.curvature[4 * 8] = 0.14;
        masks.ambient_occlusion[4 * 8] = 0.10;
        masks.thickness[6] = 0.12;

        let axle_base = MaterialStack::cobalt_axle_mech(
            LinearRgb::new(0.08, 0.17, 0.36),
            LinearRgb::new(0.76, 0.81, 0.88),
            LinearRgb::new(0.04, 0.045, 0.055),
            LinearRgb::new(0.28, 0.22, 0.16),
            LinearRgb::new(0.32, 0.30, 0.27),
        )
        .with_patina_strength(0.0);
        let axle_aged = axle_base.clone().with_patina_strength(0.65);

        let base_baked = axle_base.bake(8, 8, &masks).expect("axle base bake");
        let aged_baked = axle_aged.bake(8, 8, &masks).expect("axle aged bake");

        // At patina 0.0 (Base Finish), flat panel and chamfer have identical clean metallic coating.
        assert_ne!(base_baked.albedo_rgba8, aged_baked.albedo_rgba8);
        assert!(
            pixel_luma(&aged_baked, 4, 0) > pixel_luma(&base_baked, 4, 0),
            "Aged Finish must brighten convex chamfers via Chamfer Rub"
        );
        assert!(
            pixel_luma(&aged_baked, 0, 4) < pixel_luma(&aged_baked, 0, 0),
            "Aged Finish must darken occluded concave recesses via Recess Buildup"
        );

        let brute = MaterialStack::ossified_brute_flesh(
            LinearRgb::new(0.56, 0.55, 0.52),
            LinearRgb::new(0.09, 0.05, 0.05),
            LinearRgb::new(0.78, 0.75, 0.68),
            LinearRgb::new(0.44, 0.09, 0.08),
        );
        let brute_baked = brute.bake(8, 8, &masks).expect("brute bake");
        assert!(
            pixel_luma(&brute_baked, 0, 4) < pixel_luma(&brute_baked, 4, 0),
            "Ossified Brute must darken crevices below bleached bony ridges"
        );
        assert_eq!(brute.layers.len(), 5);
        assert!(matches!(
            brute.layers[2].mask,
            SmartMask::RecessGrime { .. }
        ));
        assert!(matches!(
            brute.layers[4].mask,
            SmartMask::ChamferWear { .. }
        ));

        // JSON round-trip preserves patina_strength and backward-compat default when omitted.
        let json = serde_json::to_string(&axle_aged).expect("serialize axle");
        let roundtrip: MaterialStack = serde_json::from_str(&json).expect("deserialize axle");
        assert!((roundtrip.patina_strength - 0.65).abs() < 1e-6);
    }

    #[test]
    fn cavity_convexity_and_combined_masks_follow_geometry() {
        let (w, h) = (8u32, 8u32);
        let mut masks = GeometryMasks::flat(w, h);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let idx = y * w as usize + x;
                if x < 4 {
                    masks.curvature[idx] = 0.18;
                    masks.ambient_occlusion[idx] = 0.22;
                    masks.world_position[idx] = [0.0, 0.1, 0.0];
                } else {
                    masks.curvature[idx] = 0.88;
                    masks.ambient_occlusion[idx] = 0.96;
                    masks.world_position[idx] = [0.0, 1.4, 0.0];
                }
            }
        }

        let cavity = MaterialStack::new("Cavity")
            .with_layer(MaterialLayer::new(
                "Base",
                LayerSurface::solid(LinearRgb::new(0.7, 0.7, 0.7), 0.5, 0.0),
                SmartMask::Full,
            ))
            .with_layer(MaterialLayer::new(
                "Dirt",
                LayerSurface::solid(LinearRgb::new(0.05, 0.04, 0.03), 0.9, 0.0),
                SmartMask::Cavity {
                    ao_weight: 0.7,
                    curvature_weight: 0.7,
                    contrast: 1.4,
                },
            ));
        let cavity_baked = cavity.bake(w, h, &masks).expect("cavity bake");
        assert!(
            pixel_luma(&cavity_baked, 1, 4) < pixel_luma(&cavity_baked, 6, 4) - 0.15,
            "cavity dirt should collect in occluded concave texels"
        );

        let bone = MaterialStack::new("Bone")
            .with_layer(MaterialLayer::new(
                "Base",
                LayerSurface::solid(LinearRgb::new(0.2, 0.18, 0.16), 0.6, 0.0),
                SmartMask::Full,
            ))
            .with_layer(MaterialLayer::new(
                "Ridge",
                LayerSurface::solid(LinearRgb::new(0.85, 0.82, 0.74), 0.4, 0.0),
                SmartMask::Convexity {
                    threshold: 0.58,
                    sharpness: 6.0,
                },
            ));
        let bone_baked = bone.bake(w, h, &masks).expect("convexity bake");
        assert!(
            pixel_luma(&bone_baked, 6, 4) > pixel_luma(&bone_baked, 1, 4) + 0.15,
            "convex ridges should expose bone"
        );

        let blood_mask = SmartMask::Cavity {
            ao_weight: 0.6,
            curvature_weight: 0.7,
            contrast: 1.3,
        }
        .multiply(SmartMask::HeightGradient {
            from_y: 1.4,
            to_y: 0.1,
        })
        .breakup(6.0, 0.0, 7);
        let blood = MaterialStack::new("Blood")
            .with_layer(MaterialLayer::new(
                "Base",
                LayerSurface::solid(LinearRgb::new(0.55, 0.52, 0.48), 0.55, 0.0),
                SmartMask::Full,
            ))
            .with_layer(MaterialLayer::new(
                "Dried Blood",
                LayerSurface::solid(LinearRgb::new(0.35, 0.05, 0.04), 0.45, 0.0),
                blood_mask,
            ));
        let blood_baked = blood.bake(w, h, &masks).expect("combined blood bake");
        assert!(
            pixel_rgb(&blood_baked, 1, 4)[0] > pixel_rgb(&blood_baked, 1, 4)[1],
            "dried blood should tint low cavities red"
        );

        let mut baked_cavity_masks = GeometryMasks::flat(w, h);
        let mut cavity_map = vec![0.0_f32; (w * h) as usize];
        for y in 0..h as usize {
            for x in 0..4 {
                cavity_map[y * w as usize + x] = 1.0;
            }
        }
        baked_cavity_masks
            .overlay_cavity(&cavity_map)
            .expect("overlay baked cavity");
        let overlay_baked = cavity
            .bake(w, h, &baked_cavity_masks)
            .expect("baked cavity overlay bake");
        assert!(
            pixel_luma(&overlay_baked, 1, 4) < pixel_luma(&overlay_baked, 6, 4) - 0.15,
            "a baked cavity map should drive the cavity mask even on flat AO/curvature"
        );

        let flesh = MaterialStack::creature_flesh(
            LinearRgb::new(0.56, 0.54, 0.50),
            LinearRgb::new(0.12, 0.09, 0.07),
            LinearRgb::new(0.32, 0.05, 0.04),
            LinearRgb::new(0.78, 0.75, 0.68),
        );
        flesh
            .bake(w, h, &masks)
            .expect("creature flesh preset must bake");
        let chain = MaterialStack::rusty_chain_metal(
            LinearRgb::new(0.18, 0.18, 0.19),
            LinearRgb::new(0.42, 0.18, 0.07),
            LinearRgb::new(0.55, 0.56, 0.58),
        );
        chain
            .bake(w, h, &masks)
            .expect("rusty chain preset must bake");
    }
}
