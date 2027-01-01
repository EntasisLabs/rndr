//! Deterministic incremental asset pipeline DAG, stage caching, and compilation reports.
//!
//! This module orchestrates the 7-stage production compilation pipeline for
//! `rndr_pipeline`:
//!
//! 1. [`StageKind::SourceGeometry`] — evaluates an analytic [`SdfField`],
//!    non-destructive [`ModifierStack`], or [`KitbashAssembly`] into a
//!    high-resolution [`MeshArtifact`].
//! 2. [`StageKind::RetopoAndUv`] — produces a game-ready low-poly target mesh
//!    and UV layout.
//! 3. [`StageKind::HighToLowBake`] — transfers high-poly surface detail and
//!    geometry masks onto the low-poly UV layout.
//! 4. [`StageKind::MaterialCook`] — evaluates geometry-aware procedural PBR
//!    texture maps.
//! 5. [`StageKind::RigAndCorrectives`] — constructs skeletal hierarchy,
//!    skinning weights, and corrective shapes.
//! 6. [`StageKind::SkinAwareLods`] — generates a monotonic
//!    [`rndr_motion::SkinnedLodChain`] preserving skinning, UV seams, and
//!    material boundaries.
//! 7. [`StageKind::GlbPackage`] — packages the final binary glTF 2.0 (`.glb`)
//!    payload.
//!
//! Each stage is keyed by a deterministic FNV-1a 64-bit Merkle-chained
//! [`StageHash`]. Downstream stages depend only on the exact upstream stage
//! hashes they consume, so tweaking material parameters re-cooks only
//! [`StageKind::MaterialCook`] and [`StageKind::GlbPackage`], while tweaking
//! LOD ratios re-runs only [`StageKind::SkinAwareLods`] and
//! [`StageKind::GlbPackage`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f32::consts::{PI, TAU};
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use glam::{Quat, Vec2, Vec3};
use rndr_character::{
    BoneId, Character, Corner as CharacterCorner, Maps, Material, Mesh as CharacterMesh,
    PbrExtensions, Picture, PointId, ShapeKey, Weights,
};
use rndr_core::Color;
use rndr_motion::{
    simplify_skinned_mesh, BakedPbrMaps, GeometryMasks, Look, MorphTargetDelta, SimplifiedMesh,
    SimplifyOptions, SkinInfluence, SkinnedLodChain, SkinnedMeshInput, SkinnedSimplifiedMesh,
    SkinnedSimplifyOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::bake::BakedMeshMaps;
use crate::bake::{
    auto_retopologize, bake_high_to_low_with_options, compute_vertex_tangents,
    resolve_bake_memory_budget, unwrap_and_pack_uvs, BakeConfig, BakeQualityOptions, BakeTriMesh,
    DensityMask, GuideCurve, RetopoConfig, UvUnwrapConfig,
};
use crate::bundle::{
    compute_acmr, optimize_vertex_cache, CollisionProxy, PbrSurfaceHints, ProxyBuildConfig,
    StreamingAssetBundle, StreamingLodEntry,
};
use crate::creature::{
    AnatomyAttachment, CorrectiveShapeSpec, CreatureBaseMesh, CreatureBuilder,
    CreatureMaterialSpec, SkeletonTemplate, SkinBindConfig,
};
use crate::material_stack::{
    CustomMaskBitmap, LayerSurface, LinearRgb, MaterialLayer, MaterialStack, SmartMask,
    StackBlendMode,
};
use crate::poly_edit::{
    HalfEdgeMesh, KitbashAssembly, Modifier, ModifierStack, RenderTriMesh, SymmetryAxis,
};
use crate::sculpt_stroke::{apply_strokes, MultiresStrokeSpec, StrokeAlpha};
use crate::sculpt_surface::{
    build_sculpt_surface, SculptSurfaceSpec, DEFAULT_SCULPT_VERTEX_BUDGET,
};
use crate::sdf_sculpt::{
    extract_surface_mesh, ExtractedMesh, MultiresAlpha, MultiresSculpt, SdfBoolOp, SdfField,
    SdfMirror, SdfNoiseKind, SdfPrimitive, SparseSdfGrid,
};

/// FNV-1a 64-bit offset basis.
const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;

/// FNV-1a 64-bit prime multiplier.
const FNV1A_PRIME: u64 = 0x0000_0100_0000_01b3;

// =============================================================================
// 1. Stable Content Hashing (`StageHash`, `HashBuilder`) & Stage Taxonomy
// =============================================================================

/// Stable 64-bit content hash uniquely identifying a pipeline stage's inputs
/// and upstream dependency hashes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StageHash(pub u64);

impl StageHash {
    /// Returns the underlying 64-bit hash value.
    #[inline]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for StageHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// Deterministic, platform-independent FNV-1a 64-bit content hasher.
///
/// Floats are canonicalized (`-0.0` → `+0.0`, NaN → canonical quiet NaN) and
/// all integers use little-endian byte order so identical recipes produce
/// identical [`StageHash`] values across runs, architectures, and OSes.
#[derive(Clone, Copy, Debug)]
pub struct HashBuilder {
    state: u64,
}

impl Default for HashBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl HashBuilder {
    /// Creates a new [`HashBuilder`] initialized with the FNV-1a 64-bit offset basis.
    #[inline]
    pub const fn new() -> Self {
        Self {
            state: FNV1A_OFFSET_BASIS,
        }
    }

    /// Mixes raw bytes into the running hash.
    #[inline]
    pub fn write_bytes(&mut self, bytes: &[u8]) -> &mut Self {
        let mut h = self.state;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(FNV1A_PRIME);
        }
        self.state = h;
        self
    }

    /// Mixes a single byte into the running hash.
    #[inline]
    pub fn write_u8(&mut self, value: u8) -> &mut Self {
        self.write_bytes(&[value])
    }

    /// Mixes a `u32` (little-endian) into the running hash.
    #[inline]
    pub fn write_u32(&mut self, value: u32) -> &mut Self {
        self.write_bytes(&value.to_le_bytes())
    }

    /// Mixes a `u64` (little-endian) into the running hash.
    #[inline]
    pub fn write_u64(&mut self, value: u64) -> &mut Self {
        self.write_bytes(&value.to_le_bytes())
    }

    /// Mixes a `usize` widened to `u64` (little-endian) for pointer-width independence.
    #[inline]
    pub fn write_usize(&mut self, value: usize) -> &mut Self {
        self.write_u64(value as u64)
    }

    /// Mixes an `f32` after canonicalizing `-0.0` to `+0.0` and NaN to a single bit pattern.
    #[inline]
    pub fn write_f32(&mut self, value: f32) -> &mut Self {
        let canonical = if value == 0.0 {
            0.0_f32
        } else if value.is_nan() {
            f32::NAN
        } else {
            value
        };
        self.write_u32(canonical.to_bits())
    }

    /// Mixes a boolean as `0u8` (`false`) or `1u8` (`true`).
    #[inline]
    pub fn write_bool(&mut self, value: bool) -> &mut Self {
        self.write_u8(u8::from(value))
    }

    /// Mixes a length-prefixed UTF-8 string into the running hash.
    #[inline]
    pub fn write_str(&mut self, value: &str) -> &mut Self {
        self.write_usize(value.len());
        self.write_bytes(value.as_bytes())
    }

    /// Mixes a 3D vector `(x, y, z)` using canonicalized `f32` components.
    #[inline]
    pub fn write_vec3(&mut self, value: Vec3) -> &mut Self {
        self.write_f32(value.x)
            .write_f32(value.y)
            .write_f32(value.z)
    }

    /// Mixes a quaternion `(x, y, z, w)` using canonicalized `f32` components.
    #[inline]
    pub fn write_quat(&mut self, value: Quat) -> &mut Self {
        self.write_f32(value.x)
            .write_f32(value.y)
            .write_f32(value.z)
            .write_f32(value.w)
    }

    /// Mixes an upstream [`StageHash`] dependency into the running hash.
    #[inline]
    pub fn write_stage_hash(&mut self, dep: StageHash) -> &mut Self {
        self.write_u64(dep.0)
    }

    /// Finalizes and returns the resulting [`StageHash`].
    #[inline]
    pub const fn finish(&self) -> StageHash {
        StageHash(self.state)
    }
}

/// Logical compilation stage inside the incremental asset pipeline DAG.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum StageKind {
    /// Evaluates source geometry (`SdfField`, `ModifierStack`, or `KitbashAssembly`).
    SourceGeometry,
    /// Retopologizes high-poly geometry to a game-ready low-poly target with UVs.
    RetopoAndUv,
    /// Bakes high-to-low surface detail and geometry masks (AO, curvature, thickness).
    HighToLowBake,
    /// Evaluates geometry-aware procedural PBR textures.
    MaterialCook,
    /// Builds skeleton template, attachments, auto-skinning weights, and PSD shapes.
    RigAndCorrectives,
    /// Generates a skin-, morph-, UV-seam-, and material-aware LOD chain.
    SkinAwareLods,
    /// Packages the compiled asset into a binary glTF 2.0 (`.glb`) buffer.
    GlbPackage,
}

impl StageKind {
    /// All 7 pipeline stages in valid topological execution order.
    pub const ALL_ORDERED: [StageKind; 7] = [
        StageKind::SourceGeometry,
        StageKind::RetopoAndUv,
        StageKind::HighToLowBake,
        StageKind::MaterialCook,
        StageKind::RigAndCorrectives,
        StageKind::SkinAwareLods,
        StageKind::GlbPackage,
    ];

    /// Direct upstream DAG dependencies of this stage.
    pub const fn dependencies(self) -> &'static [StageKind] {
        match self {
            Self::SourceGeometry => &[],
            Self::RetopoAndUv => &[Self::SourceGeometry],
            Self::HighToLowBake => &[Self::SourceGeometry, Self::RetopoAndUv],
            Self::MaterialCook => &[Self::HighToLowBake],
            Self::RigAndCorrectives => &[Self::RetopoAndUv],
            Self::SkinAwareLods => &[Self::RetopoAndUv, Self::RigAndCorrectives],
            Self::GlbPackage => &[
                Self::SkinAwareLods,
                Self::MaterialCook,
                Self::RigAndCorrectives,
            ],
        }
    }

    /// Stable numeric domain-separation tag for hashing.
    const fn tag(self) -> u8 {
        match self {
            Self::SourceGeometry => 1,
            Self::RetopoAndUv => 2,
            Self::HighToLowBake => 3,
            Self::MaterialCook => 4,
            Self::RigAndCorrectives => 5,
            Self::SkinAwareLods => 6,
            Self::GlbPackage => 7,
        }
    }

    /// Human-readable stage identifier for diagnostics and reports.
    pub const fn label(self) -> &'static str {
        match self {
            Self::SourceGeometry => "SourceGeometry",
            Self::RetopoAndUv => "RetopoAndUv",
            Self::HighToLowBake => "HighToLowBake",
            Self::MaterialCook => "MaterialCook",
            Self::RigAndCorrectives => "RigAndCorrectives",
            Self::SkinAwareLods => "SkinAwareLods",
            Self::GlbPackage => "GlbPackage",
        }
    }
}

impl fmt::Display for StageKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

// =============================================================================
// 2. Declarative `AssetRecipe` & Stage Specs
// =============================================================================

/// Procedural brush alpha pattern applied during [`GeometrySource::Multires`] sculpting.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum MultiresAlphaKind {
    /// Smooth quartic dome falloff `(1 - r^2)^2`.
    SoftDome,
    /// Overlapping organic reptile or armor scale pattern.
    Scales,
    /// Raised circular ring of evenly spaced embossed rivets.
    RivetRing,
    /// Sharp pinched crease or ridge profile `(1 - r)^2`.
    CreaseLine,
}

/// Declarative tangent-space displacement stamp applied to a multiresolution sculpt stack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MultiresStampSpec {
    /// World-space brush center projected onto the target subdivision level.
    pub center: Vec3,
    /// World-space brush influence half-width around [`Self::center`].
    pub extent: f32,
    /// Signed displacement magnitude along the local surface normal.
    pub strength: f32,
    /// Procedural alpha falloff pattern.
    pub alpha: MultiresAlphaKind,
    /// Subdivision level index (`0` = base cage, clamped to `subdivision_levels`).
    pub level: usize,
}

/// Declarative source geometry input for [`StageKind::SourceGeometry`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GeometrySource {
    /// Sparse chunked voxel SDF remeshing and Surface Nets extraction.
    Sdf {
        /// Analytic signed distance field tree.
        field: SdfField,
        /// World-space voxel edge length.
        voxel_size: f32,
        /// Half-width of the allocated narrow band in voxels.
        narrow_band_voxels: f32,
        /// Number of Laplacian clay smoothing iterations applied before extraction.
        smooth_iterations: u32,
    },
    /// Non-destructive half-edge [`ModifierStack`] evaluation.
    PolyStack {
        /// Base half-edge mesh and ordered modifier stack.
        stack: ModifierStack,
        /// Dihedral angle threshold in degrees for automatic hard-normal splitting.
        auto_smooth_deg: f32,
    },
    /// Hierarchical pivot-based [`KitbashAssembly`] evaluation.
    Kitbash {
        /// Modular kitbash part library and transform hierarchy.
        assembly: KitbashAssembly,
        /// Dihedral angle threshold in degrees for automatic hard-normal splitting.
        auto_smooth_deg: f32,
    },
    /// Multiresolution Loop-subdivision sculpt stack with stamps and curve strokes.
    Multires {
        /// Editable coarse half-edge control cage converted to level `0`.
        base_mesh: HalfEdgeMesh,
        /// Number of 1-to-4 Loop subdivision levels built above the base cage.
        subdivision_levels: u32,
        /// Ordered procedural surface displacement stamps applied across levels.
        stamps: Vec<MultiresStampSpec>,
        /// Ordered sculpt brush strokes applied after [`Self::Multires::stamps`].
        #[serde(default)]
        strokes: Vec<MultiresStrokeSpec>,
    },
    /// Dual-contoured, SDF-projected, budgeted Loop surface that keeps analytic detail.
    SculptSurface {
        /// Analytic signed distance field that owns the target surface.
        field: SdfField,
        /// Cage voxel edge length in world units.
        voxel_size: f32,
        /// Narrow-band half-width in voxels.
        narrow_band_voxels: f32,
        /// Loop subdivision levels applied after the projected cage.
        subdivision_levels: u32,
        /// When `true`, cage and subdivided vertices are projected onto the SDF.
        project_to_sdf: bool,
        /// Dihedral angle in degrees above which an edge is treated as a crease.
        crease_angle_deg: f32,
        /// Maximum vertex count retained during subdivision.
        max_vertices: usize,
        /// High-frequency mesh displacement amplitude applied after SDF projection.
        #[serde(default)]
        micro_amplitude: f32,
        /// High-frequency mesh displacement spatial frequency.
        #[serde(default)]
        micro_frequency: f32,
        /// Fractal octave count for mesh micro-displacement.
        #[serde(default)]
        micro_octaves: u32,
        /// Deterministic seed for mesh micro-displacement.
        #[serde(default)]
        micro_seed: u32,
        /// Mesh chain runs merged after sculpt extraction so thin links survive.
        #[serde(default)]
        chain_runs: Vec<crate::sculpt_surface::ChainRunSpec>,
    },
}

/// Configuration for [`StageKind::RetopoAndUv`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RetopoStageSpec {
    /// Enables retopology/decimation and UV generation when `true`.
    pub enabled: bool,
    /// Target triangle budget for the low-poly mesh (`0` keeps source density).
    pub target_triangles: usize,
    /// Dihedral angle threshold in degrees used to cut UV charts.
    pub uv_angle_threshold_deg: f32,
    /// Minimum gutter width in texels separating packed UV islands.
    pub uv_gutter_px: u32,
    /// Square UV atlas target dimension in texels.
    pub uv_atlas_size: u32,
}

impl Default for RetopoStageSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            target_triangles: 1500,
            uv_angle_threshold_deg: 66.0,
            uv_gutter_px: 4,
            uv_atlas_size: 1024,
        }
    }
}

fn default_bake_supersample() -> u32 {
    1
}

/// Configuration for [`StageKind::HighToLowBake`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BakeStageSpec {
    /// Enables high-to-low detail and geometry mask baking when `true`.
    pub enabled: bool,
    /// Output baked texture width in texels.
    pub texture_width: u32,
    /// Output baked texture height in texels.
    pub texture_height: u32,
    /// Outward ray-origin extrusion offset along the low-poly surface normal.
    pub cage_offset: f32,
    /// Maximum ray cast search distance for high-poly surface intersections.
    pub max_ray_distance: f32,
    /// Hemisphere sample count for ambient occlusion baking.
    pub ao_samples: u32,
    /// Inverted-hemisphere sample count for subsurface thickness baking.
    pub thickness_samples: u32,
    /// Edge dilation pass count in texels to eliminate UV seam mip bleeding.
    pub dilation_px: u32,
    /// Per-texel supersampling factor (`1` = single center ray, `2` = 2×2 RGSS 4spp).
    #[serde(default = "default_bake_supersample")]
    pub supersample: u32,
    /// When `true`, retain the full high-to-low maps and embed AO, cavity,
    /// curvature, height, displacement, and sculpt normals in the packaged GLB.
    /// Existing quality tiers leave this `false` so their outputs stay unchanged.
    #[serde(default)]
    pub export_detail_maps: bool,
    /// UV tile edge in texels (`0` = auto: tile at 512 when either dimension exceeds 1024).
    #[serde(default)]
    pub tile_size: u32,
    /// Peak absolute displacement in meters used to encode the displacement map
    /// (`0` = use the bake's own peak).
    #[serde(default)]
    pub displacement_range: f32,
    /// Viewport parallax scale written into `extras.rndr_bake_maps` (`0` = derive from displacement).
    #[serde(default)]
    pub parallax_scale: f32,
    /// Peak bake allocation in bytes. `0` selects [`crate::DEFAULT_BAKE_MEMORY_BUDGET`].
    #[serde(default)]
    pub memory_budget_bytes: u64,
}

impl Default for BakeStageSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            texture_width: 512,
            texture_height: 512,
            cage_offset: 0.05,
            max_ray_distance: 0.25,
            ao_samples: 16,
            thickness_samples: 8,
            dilation_px: 4,
            supersample: 1,
            export_detail_maps: false,
            tile_size: 0,
            displacement_range: 0.0,
            parallax_scale: 0.0,
            memory_budget_bytes: 0,
        }
    }
}

/// One named material slot cooked onto triangles that share a material ID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialSlotSpec {
    /// Material ID written by [`SdfField::evaluate_material`] or mesh authoring.
    pub slot: u32,
    /// Human-readable slot name (`flesh`, `bone`, `horn`, `iron`, `cloth`).
    pub name: String,
    /// Procedural stack cooked for this slot.
    pub stack: MaterialStack,
}

/// Bake output retained for material compositing and sculpt-normal packaging.
#[derive(Clone, Debug)]
pub struct BakeStageResult {
    /// Geometry masks consumed by [`StageKind::MaterialCook`].
    pub masks: GeometryMasks,
    /// Full high-to-low maps, including tangent normals and material IDs.
    /// Shared so cache hits and detail-map export do not clone the atlas.
    pub maps: Option<Arc<BakedMeshMaps>>,
}

/// Deterministic, hashable configuration for [`StageKind::MaterialCook`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialStageSpec {
    /// Named material preset or smart-material recipe identifier.
    pub preset_name: String,
    /// Explicit monotonic revision bump for external shader/preset changes.
    pub revision_tag: u64,
    /// Deterministic ordered scalar parameters (e.g. `"wear_amount"`, `"roughness"`).
    pub params: BTreeMap<String, f32>,
    /// Deterministic ordered RGB color parameters in linear or sRGB `[r, g, b]`.
    pub colors: BTreeMap<String, [f32; 3]>,
}

impl Default for MaterialStageSpec {
    fn default() -> Self {
        Self {
            preset_name: "default".to_string(),
            revision_tag: 1,
            params: BTreeMap::new(),
            colors: BTreeMap::new(),
        }
    }
}

/// Configuration for [`StageKind::RigAndCorrectives`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RigStageSpec {
    /// Enables skeleton, auto-skinning, and corrective shape generation when `true`.
    pub enabled: bool,
    /// Named rig template identifier (e.g. `"biped"`, `"quadruped"`, `"winged"`).
    pub template_name: String,
    /// Uniform world-space rig scale multiplier.
    pub scale: f32,
    /// Explicit monotonic revision bump for rig template changes.
    pub revision_tag: u64,
}

impl Default for RigStageSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            template_name: String::new(),
            scale: 1.0,
            revision_tag: 1,
        }
    }
}

/// Configuration for [`StageKind::SkinAwareLods`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LodStageSpec {
    /// Triangle retention ratios per LOD level (`0.0..=1.0`, finest to coarsest).
    pub ratios: Vec<f32>,
    /// Maximum view distances for each corresponding LOD level.
    pub distances: Vec<f32>,
    /// Locks edges along material-slot transitions during simplification.
    pub preserve_material_boundaries: bool,
    /// Penalizes edge collapses across UV chart cut seams.
    pub preserve_uv_seams: bool,
}

impl Default for LodStageSpec {
    fn default() -> Self {
        Self {
            ratios: vec![1.0, 0.5, 0.25],
            distances: vec![10.0, 25.0, 60.0],
            preserve_material_boundaries: true,
            preserve_uv_seams: true,
        }
    }
}

/// Complete declarative recipe describing an asset compiled through the
/// incremental 7-stage pipeline DAG.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssetRecipe {
    /// Human-readable asset identifier embedded in reports and `.glb` packages.
    pub name: String,
    /// Authoritative source geometry definition.
    pub source: GeometrySource,
    /// Retopology and UV layout settings.
    pub retopo: RetopoStageSpec,
    /// High-to-low detail and geometry mask baking settings.
    pub bake: BakeStageSpec,
    /// Procedural PBR material parameters.
    pub material: MaterialStageSpec,
    /// Optional per-region material slots. Empty keeps the single-stack cook.
    #[serde(default)]
    pub material_slots: Vec<MaterialSlotSpec>,
    /// Rigging, skinning, and corrective shape settings.
    pub rig: RigStageSpec,
    /// Multi-resolution skin-aware LOD generation settings.
    pub lods: LodStageSpec,
}

impl AssetRecipe {
    /// Creates an [`AssetRecipe`] with the given `name` and `source`, using
    /// default settings for all downstream stages.
    pub fn new(name: impl Into<String>, source: GeometrySource) -> Self {
        Self {
            name: name.into(),
            source,
            retopo: RetopoStageSpec::default(),
            bake: BakeStageSpec::default(),
            material: MaterialStageSpec::default(),
            material_slots: Vec::new(),
            rig: RigStageSpec::default(),
            lods: LodStageSpec::default(),
        }
    }

    /// Computes Merkle-chained deterministic [`StageHash`] keys for all 7 stages.
    ///
    /// Dependency chaining:
    /// - `SourceGeometry`: hashes `self.source`
    /// - `RetopoAndUv`: hashes `(hash(SourceGeometry), self.retopo)`
    /// - `HighToLowBake`: hashes `(hash(SourceGeometry), hash(RetopoAndUv), self.bake)`
    /// - `MaterialCook`: hashes `(hash(HighToLowBake), self.material)`
    /// - `RigAndCorrectives`: hashes `(hash(RetopoAndUv), self.rig)`
    /// - `SkinAwareLods`: hashes `(hash(RetopoAndUv), hash(RigAndCorrectives), self.lods)`
    /// - `GlbPackage`: hashes `(hash(SkinAwareLods), hash(MaterialCook), hash(RigAndCorrectives), self.name)`
    pub fn stage_hashes(&self) -> BTreeMap<StageKind, StageHash> {
        // 1. SourceGeometry
        let mut h_source = HashBuilder::new();
        h_source.write_u8(StageKind::SourceGeometry.tag());
        hash_geometry_source(&mut h_source, &self.source);
        let source_hash = h_source.finish();

        // 2. RetopoAndUv
        let mut h_retopo = HashBuilder::new();
        h_retopo
            .write_u8(StageKind::RetopoAndUv.tag())
            .write_stage_hash(source_hash);
        hash_retopo_spec(&mut h_retopo, &self.retopo);
        let retopo_hash = h_retopo.finish();

        // 3. HighToLowBake
        let mut h_bake = HashBuilder::new();
        h_bake
            .write_u8(StageKind::HighToLowBake.tag())
            .write_stage_hash(source_hash)
            .write_stage_hash(retopo_hash);
        hash_bake_spec(&mut h_bake, &self.bake);
        let bake_hash = h_bake.finish();

        // 4. MaterialCook
        let mut h_material = HashBuilder::new();
        h_material
            .write_u8(StageKind::MaterialCook.tag())
            .write_stage_hash(bake_hash);
        hash_material_spec(&mut h_material, &self.material);
        h_material.write_usize(self.material_slots.len());
        for slot in &self.material_slots {
            h_material.write_u32(slot.slot).write_str(&slot.name);
            hash_material_stack(&mut h_material, &slot.stack);
        }
        let material_hash = h_material.finish();

        // 5. RigAndCorrectives
        let mut h_rig = HashBuilder::new();
        h_rig
            .write_u8(StageKind::RigAndCorrectives.tag())
            .write_stage_hash(retopo_hash);
        hash_rig_spec(&mut h_rig, &self.rig);
        let rig_hash = h_rig.finish();

        // 6. SkinAwareLods
        let mut h_lods = HashBuilder::new();
        h_lods
            .write_u8(StageKind::SkinAwareLods.tag())
            .write_stage_hash(retopo_hash)
            .write_stage_hash(rig_hash);
        hash_lod_spec(&mut h_lods, &self.lods);
        let lods_hash = h_lods.finish();

        // 7. GlbPackage
        let mut h_glb = HashBuilder::new();
        h_glb
            .write_u8(StageKind::GlbPackage.tag())
            .write_stage_hash(lods_hash)
            .write_stage_hash(material_hash)
            .write_stage_hash(rig_hash)
            .write_str(&self.name);
        let glb_hash = h_glb.finish();

        let mut map = BTreeMap::new();
        map.insert(StageKind::SourceGeometry, source_hash);
        map.insert(StageKind::RetopoAndUv, retopo_hash);
        map.insert(StageKind::HighToLowBake, bake_hash);
        map.insert(StageKind::MaterialCook, material_hash);
        map.insert(StageKind::RigAndCorrectives, rig_hash);
        map.insert(StageKind::SkinAwareLods, lods_hash);
        map.insert(StageKind::GlbPackage, glb_hash);
        map
    }
}

// =============================================================================
// Deterministic Recipe Hashing Helpers
// =============================================================================

fn hash_geometry_source(h: &mut HashBuilder, source: &GeometrySource) {
    match source {
        GeometrySource::Sdf {
            field,
            voxel_size,
            narrow_band_voxels,
            smooth_iterations,
        } => {
            h.write_u8(0)
                .write_f32(*voxel_size)
                .write_f32(*narrow_band_voxels)
                .write_u32(*smooth_iterations);
            hash_sdf_field(h, field);
        }
        GeometrySource::PolyStack {
            stack,
            auto_smooth_deg,
        } => {
            h.write_u8(1).write_f32(*auto_smooth_deg);
            hash_modifier_stack(h, stack);
        }
        GeometrySource::Kitbash {
            assembly,
            auto_smooth_deg,
        } => {
            h.write_u8(2).write_f32(*auto_smooth_deg);
            hash_kitbash_assembly(h, assembly);
        }
        GeometrySource::Multires {
            base_mesh,
            subdivision_levels,
            stamps,
            strokes,
        } => {
            h.write_u8(3).write_u32(*subdivision_levels);
            hash_half_edge_mesh(h, base_mesh);
            h.write_usize(stamps.len());
            for stamp in stamps {
                let alpha_tag = match stamp.alpha {
                    MultiresAlphaKind::SoftDome => 0u8,
                    MultiresAlphaKind::Scales => 1u8,
                    MultiresAlphaKind::RivetRing => 2u8,
                    MultiresAlphaKind::CreaseLine => 3u8,
                };
                h.write_vec3(stamp.center)
                    .write_f32(stamp.extent)
                    .write_f32(stamp.strength)
                    .write_u8(alpha_tag)
                    .write_usize(stamp.level);
            }
            if !strokes.is_empty() {
                h.write_usize(strokes.len());
                for stroke in strokes {
                    hash_stroke(h, stroke);
                }
            }
        }
        GeometrySource::SculptSurface {
            field,
            voxel_size,
            narrow_band_voxels,
            subdivision_levels,
            project_to_sdf,
            crease_angle_deg,
            max_vertices,
            micro_amplitude,
            micro_frequency,
            micro_octaves,
            micro_seed,
            chain_runs,
        } => {
            h.write_u8(4)
                .write_f32(*voxel_size)
                .write_f32(*narrow_band_voxels)
                .write_u32(*subdivision_levels)
                .write_bool(*project_to_sdf)
                .write_f32(*crease_angle_deg)
                .write_usize(*max_vertices)
                .write_f32(*micro_amplitude)
                .write_f32(*micro_frequency)
                .write_u32(*micro_octaves)
                .write_u32(*micro_seed)
                .write_usize(chain_runs.len());
            for run in chain_runs {
                h.write_usize(run.points.len());
                for point in &run.points {
                    h.write_vec3(*point);
                }
                h.write_f32(run.link_major)
                    .write_f32(run.link_minor)
                    .write_f32(run.wire)
                    .write_u32(run.material_id);
            }
            hash_sdf_field(h, field);
        }
    }
}

fn hash_stroke(h: &mut HashBuilder, stroke: &MultiresStrokeSpec) {
    use crate::poly_edit::SymmetryAxis;
    use crate::sculpt_stroke::{SculptBrushKind, StrokeCurveKind};

    let brush_tag = match stroke.brush {
        SculptBrushKind::Clay => 0u8,
        SculptBrushKind::Inflate => 1u8,
        SculptBrushKind::Pinch => 2u8,
        SculptBrushKind::Crease => 3u8,
        SculptBrushKind::Smooth => 4u8,
        SculptBrushKind::Flatten => 5u8,
    };
    let curve_tag = match stroke.curve {
        StrokeCurveKind::Polyline => 0u8,
        StrokeCurveKind::Spline => 1u8,
    };
    h.write_u8(brush_tag)
        .write_u8(curve_tag)
        .write_f32(stroke.strength)
        .write_f32(stroke.spacing)
        .write_usize(stroke.level);
    match stroke.mirror {
        None => {
            h.write_u8(0);
        }
        Some(SymmetryAxis::X) => {
            h.write_u8(1);
        }
        Some(SymmetryAxis::Y) => {
            h.write_u8(2);
        }
        Some(SymmetryAxis::Z) => {
            h.write_u8(3);
        }
    }
    match &stroke.alpha {
        StrokeAlpha::SoftDome => {
            h.write_u8(0);
        }
        StrokeAlpha::Wrinkle {
            frequency,
            angle_radians,
        } => {
            h.write_u8(1)
                .write_f32(*frequency)
                .write_f32(*angle_radians);
        }
        StrokeAlpha::Crack { seed } => {
            h.write_u8(2).write_u32(*seed);
        }
        StrokeAlpha::Pore { frequency } => {
            h.write_u8(3).write_f32(*frequency);
        }
        StrokeAlpha::Scar => {
            h.write_u8(4);
        }
        StrokeAlpha::Image {
            width,
            height,
            samples,
        } => {
            h.write_u8(5).write_u32(*width).write_u32(*height);
            h.write_usize(samples.len());
            for sample in samples {
                h.write_f32(*sample);
            }
        }
        StrokeAlpha::ImagePath { path } => {
            h.write_u8(6).write_str(path);
            match std::fs::read(path) {
                Ok(bytes) => {
                    h.write_u8(1).write_usize(bytes.len()).write_bytes(&bytes);
                }
                Err(_) => {
                    h.write_u8(0);
                }
            }
        }
    }
    h.write_usize(stroke.points.len());
    for point in &stroke.points {
        h.write_vec3(point.position)
            .write_f32(point.radius)
            .write_f32(point.pressure);
    }
}

fn hash_sdf_field(h: &mut HashBuilder, field: &SdfField) {
    h.write_usize(field.nodes.len());
    for node in &field.nodes {
        match node.op {
            SdfBoolOp::Union => {
                h.write_u8(0);
            }
            SdfBoolOp::SmoothUnion { blend } => {
                h.write_u8(1).write_f32(blend);
            }
            SdfBoolOp::Subtract => {
                h.write_u8(2);
            }
            SdfBoolOp::SmoothSubtract { blend } => {
                h.write_u8(3).write_f32(blend);
            }
            SdfBoolOp::Intersect => {
                h.write_u8(4);
            }
            SdfBoolOp::SmoothIntersect { blend } => {
                h.write_u8(5).write_f32(blend);
            }
        }
        match node.primitive {
            SdfPrimitive::Sphere { center, extent } => {
                h.write_u8(0).write_vec3(center).write_f32(extent);
            }
            SdfPrimitive::Ellipsoid { center, half_axes } => {
                h.write_u8(1).write_vec3(center).write_vec3(half_axes);
            }
            SdfPrimitive::Capsule {
                start,
                end,
                thickness,
            } => {
                h.write_u8(2)
                    .write_vec3(start)
                    .write_vec3(end)
                    .write_f32(thickness);
            }
            SdfPrimitive::RoundedBox {
                center,
                half_extents,
                rounding,
            } => {
                h.write_u8(3)
                    .write_vec3(center)
                    .write_vec3(half_extents)
                    .write_f32(rounding);
            }
            SdfPrimitive::TaperedLimb {
                start,
                end,
                start_thickness,
                end_thickness,
            } => {
                h.write_u8(4)
                    .write_vec3(start)
                    .write_vec3(end)
                    .write_f32(start_thickness)
                    .write_f32(end_thickness);
            }
            SdfPrimitive::CurvedHorn {
                base,
                mid,
                tip,
                base_thickness,
                tip_thickness,
            } => {
                h.write_u8(5)
                    .write_vec3(base)
                    .write_vec3(mid)
                    .write_vec3(tip)
                    .write_f32(base_thickness)
                    .write_f32(tip_thickness);
            }
            SdfPrimitive::Torus {
                center,
                axis,
                major_extent,
                minor_thickness,
            } => {
                h.write_u8(6)
                    .write_vec3(center)
                    .write_vec3(axis)
                    .write_f32(major_extent)
                    .write_f32(minor_thickness);
            }
            SdfPrimitive::SplineTube {
                ref points,
                ref radii,
            } => {
                h.write_u8(7).write_usize(points.len());
                for point in points.iter() {
                    h.write_vec3(*point);
                }
                h.write_usize(radii.len());
                for radius in radii.iter() {
                    h.write_f32(*radius);
                }
            }
            SdfPrimitive::Muscle {
                origin,
                insertion,
                origin_radius,
                insertion_radius,
                belly_radius,
            } => {
                h.write_u8(8)
                    .write_vec3(origin)
                    .write_vec3(insertion)
                    .write_f32(origin_radius)
                    .write_f32(insertion_radius)
                    .write_f32(belly_radius);
            }
            SdfPrimitive::LongBone {
                start,
                end,
                shaft_radius,
                condyle_radius,
            } => {
                h.write_u8(9)
                    .write_vec3(start)
                    .write_vec3(end)
                    .write_f32(shaft_radius)
                    .write_f32(condyle_radius);
            }
            SdfPrimitive::Rib {
                center,
                axis,
                radius,
                thickness,
                arc_radians,
                start_radians,
            } => {
                h.write_u8(10)
                    .write_vec3(center)
                    .write_vec3(axis)
                    .write_f32(radius)
                    .write_f32(thickness)
                    .write_f32(arc_radians)
                    .write_f32(start_radians);
            }
            SdfPrimitive::Skull {
                center,
                half_extents,
            } => {
                h.write_u8(11).write_vec3(center).write_vec3(half_extents);
            }
            SdfPrimitive::SpiralHorn {
                base,
                tip,
                helix_radius,
                turns,
                base_thickness,
                tip_thickness,
            } => {
                h.write_u8(12)
                    .write_vec3(base)
                    .write_vec3(tip)
                    .write_f32(helix_radius)
                    .write_f32(turns)
                    .write_f32(base_thickness)
                    .write_f32(tip_thickness);
            }
            SdfPrimitive::ClothPanel {
                center,
                half_extents,
                sag,
                tear,
                seed,
            } => {
                h.write_u8(13)
                    .write_vec3(center)
                    .write_vec3(half_extents)
                    .write_f32(sag)
                    .write_f32(tear)
                    .write_u32(seed);
            }
            SdfPrimitive::ChainLink {
                center,
                axis,
                major_extent,
                minor_extent,
                wire_thickness,
            } => {
                h.write_u8(14)
                    .write_vec3(center)
                    .write_vec3(axis)
                    .write_f32(major_extent)
                    .write_f32(minor_extent)
                    .write_f32(wire_thickness);
            }
        }
        h.write_u32(node.material_id);
        h.write_vec3(node.transform.pivot)
            .write_f32(node.transform.rotation.x)
            .write_f32(node.transform.rotation.y)
            .write_f32(node.transform.rotation.z)
            .write_f32(node.transform.rotation.w)
            .write_vec3(node.transform.scale);
        h.write_u8(match node.mirror {
            SdfMirror::X => 1,
            SdfMirror::Y => 2,
            SdfMirror::Z => 3,
            SdfMirror::None => 0,
        });
    }
    h.write_usize(field.displacements.len());
    for displacement in &field.displacements {
        h.write_u8(match displacement.kind {
            SdfNoiseKind::Fbm => 0,
            SdfNoiseKind::Ridged => 1,
            SdfNoiseKind::Voronoi => 2,
        })
        .write_f32(displacement.amplitude)
        .write_f32(displacement.frequency)
        .write_u32(displacement.octaves)
        .write_u32(displacement.seed)
        .write_f32(displacement.mask_radius)
        .write_f32(displacement.mask_falloff);
        match displacement.mask_center {
            Some(center) => {
                h.write_u8(1).write_vec3(center);
            }
            None => {
                h.write_u8(0);
            }
        }
    }
}

fn hash_symmetry_axis(h: &mut HashBuilder, axis: SymmetryAxis) {
    let tag = match axis {
        SymmetryAxis::X => 0,
        SymmetryAxis::Y => 1,
        SymmetryAxis::Z => 2,
    };
    h.write_u8(tag);
}

fn hash_half_edge_mesh(h: &mut HashBuilder, mesh: &HalfEdgeMesh) {
    let verts = mesh.vertices();
    h.write_usize(verts.len());
    for v in verts {
        h.write_vec3(v.position)
            .write_f32(v.uv[0])
            .write_f32(v.uv[1]);
    }

    let edges = mesh.edges();
    h.write_usize(edges.len());
    for e in edges {
        h.write_u32(e.half_edge.0)
            .write_f32(e.attrs.bevel_weight)
            .write_f32(e.attrs.crease)
            .write_bool(e.attrs.is_seam)
            .write_bool(e.attrs.is_sharp);
    }

    let half_edges = mesh.half_edges();
    h.write_usize(half_edges.len());
    for he in half_edges {
        h.write_u32(he.origin.0);
        match he.twin {
            Some(twin) => {
                h.write_bool(true).write_u32(twin.0);
            }
            None => {
                h.write_bool(false);
            }
        }
        h.write_u32(he.next.0)
            .write_u32(he.prev.0)
            .write_u32(he.face.0)
            .write_u32(he.edge.0);
    }

    let faces = mesh.faces();
    h.write_usize(faces.len());
    for f in faces {
        h.write_u32(f.half_edge.0)
            .write_u32(f.material_slot)
            .write_u32(f.smooth_group);
    }
}

fn hash_modifier_stack(h: &mut HashBuilder, stack: &ModifierStack) {
    hash_half_edge_mesh(h, &stack.base);
    h.write_usize(stack.modifiers.len());
    for (modifier, enabled) in &stack.modifiers {
        h.write_bool(*enabled);
        match modifier {
            Modifier::Mirror {
                axis,
                weld_threshold,
            } => {
                h.write_u8(0);
                hash_symmetry_axis(h, *axis);
                h.write_f32(*weld_threshold);
            }
            Modifier::Solidify { thickness } => {
                h.write_u8(1).write_f32(*thickness);
            }
            Modifier::Bevel {
                width,
                only_weighted,
            } => {
                h.write_u8(2).write_f32(*width).write_bool(*only_weighted);
            }
            Modifier::Subdivide { levels } => {
                h.write_u8(3).write_u32(*levels);
            }
            Modifier::LinearArray { count, offset } => {
                h.write_u8(4).write_u32(*count).write_vec3(*offset);
            }
            Modifier::RadialArray { count, axis } => {
                h.write_u8(5).write_u32(*count);
                hash_symmetry_axis(h, *axis);
            }
            Modifier::Weather {
                chip,
                dent,
                rough,
                seed,
            } => {
                h.write_u8(6)
                    .write_f32(*chip)
                    .write_f32(*dent)
                    .write_f32(*rough)
                    .write_u32(*seed);
            }
            Modifier::Carve {
                pattern,
                mode,
                origin,
                direction,
                extent,
                strength,
                height_map,
                height_width,
                height_height,
            } => {
                h.write_u8(7);
                h.write_u8(match pattern {
                    crate::hard_surface::CarvePattern::Skull => 0,
                    crate::hard_surface::CarvePattern::Rivets => 1,
                    crate::hard_surface::CarvePattern::Runes => 2,
                    crate::hard_surface::CarvePattern::Noise => 3,
                    crate::hard_surface::CarvePattern::HeightMap => 4,
                });
                h.write_u8(match mode {
                    crate::hard_surface::CarveMode::Emboss => 0,
                    crate::hard_surface::CarveMode::Deboss => 1,
                });
                h.write_vec3(*origin)
                    .write_vec3(*direction)
                    .write_f32(*extent)
                    .write_f32(*strength)
                    .write_u32(*height_width)
                    .write_u32(*height_height)
                    .write_usize(height_map.len());
                for sample in height_map {
                    h.write_f32(*sample);
                }
            }
        }
    }
}

fn hash_kitbash_assembly(h: &mut HashBuilder, assembly: &KitbashAssembly) {
    h.write_usize(assembly.parts.len());
    for (key, part) in &assembly.parts {
        h.write_str(key)
            .write_str(&part.name)
            .write_vec3(part.pivot);
        hash_half_edge_mesh(h, &part.mesh);
    }

    h.write_usize(assembly.nodes.len());
    for node in &assembly.nodes {
        h.write_str(&node.name).write_str(&node.part_name);
        match node.parent {
            Some(parent_idx) => {
                h.write_bool(true).write_usize(parent_idx);
            }
            None => {
                h.write_bool(false);
            }
        }
        h.write_vec3(node.translation)
            .write_quat(node.rotation)
            .write_vec3(node.scale);
    }
}

fn hash_retopo_spec(h: &mut HashBuilder, spec: &RetopoStageSpec) {
    h.write_bool(spec.enabled)
        .write_usize(spec.target_triangles)
        .write_f32(spec.uv_angle_threshold_deg)
        .write_u32(spec.uv_gutter_px)
        .write_u32(spec.uv_atlas_size);
}

fn hash_bake_spec(h: &mut HashBuilder, spec: &BakeStageSpec) {
    h.write_bool(spec.enabled)
        .write_u32(spec.texture_width)
        .write_u32(spec.texture_height)
        .write_f32(spec.cage_offset)
        .write_f32(spec.max_ray_distance)
        .write_u32(spec.ao_samples)
        .write_u32(spec.thickness_samples)
        .write_u32(spec.dilation_px)
        .write_u32(spec.supersample.max(1))
        .write_bool(spec.export_detail_maps)
        .write_u32(spec.tile_size)
        .write_f32(spec.displacement_range)
        .write_f32(spec.parallax_scale)
        .write_u64(resolve_bake_memory_budget(spec.memory_budget_bytes));
}

fn hash_material_stack(h: &mut HashBuilder, stack: &MaterialStack) {
    h.write_str(&stack.name)
        .write_f32(stack.bump_strength)
        .write_f32(stack.patina_strength)
        .write_usize(stack.layers.len());
    for layer in &stack.layers {
        hash_material_layer(h, layer);
    }
}

fn hash_material_layer(h: &mut HashBuilder, layer: &MaterialLayer) {
    h.write_str(&layer.name)
        .write_bool(layer.enabled)
        .write_f32(layer.opacity);
    let blend_tag = match layer.blend_mode {
        StackBlendMode::Normal => 0u8,
        StackBlendMode::Multiply => 1u8,
        StackBlendMode::Screen => 2u8,
        StackBlendMode::Overlay => 3u8,
        StackBlendMode::Add => 4u8,
        StackBlendMode::Darken => 5u8,
        StackBlendMode::Lighten => 6u8,
    };
    h.write_u8(blend_tag);
    hash_layer_surface(h, &layer.surface);
    hash_smart_mask(h, &layer.mask);
    match &layer.custom_mask {
        Some(bitmap) => {
            h.write_bool(true);
            hash_custom_mask(h, bitmap);
        }
        None => {
            h.write_bool(false);
        }
    }
}

fn hash_layer_surface(h: &mut HashBuilder, surface: &LayerSurface) {
    h.write_f32(surface.base_color.r)
        .write_f32(surface.base_color.g)
        .write_f32(surface.base_color.b)
        .write_f32(surface.roughness)
        .write_f32(surface.metallic)
        .write_f32(surface.height_offset)
        .write_f32(surface.color_variation)
        .write_f32(surface.variation_scale)
        .write_u32(surface.variation_seed);
}

fn hash_custom_mask(h: &mut HashBuilder, bitmap: &CustomMaskBitmap) {
    h.write_u32(bitmap.width)
        .write_u32(bitmap.height)
        .write_usize(bitmap.values.len());
    for value in &bitmap.values {
        h.write_f32(*value);
    }
}

fn hash_smart_mask(h: &mut HashBuilder, mask: &SmartMask) {
    match mask {
        SmartMask::Full => {
            h.write_u8(0);
        }
        SmartMask::Uniform(value) => {
            h.write_u8(1).write_f32(*value);
        }
        SmartMask::ChamferWear {
            curvature_threshold,
            sharpness,
            scratch_scale,
            scratch_contrast,
            seed,
        } => {
            h.write_u8(2)
                .write_f32(*curvature_threshold)
                .write_f32(*sharpness)
                .write_f32(*scratch_scale)
                .write_f32(*scratch_contrast)
                .write_u32(*seed);
        }
        SmartMask::ChippedPaint {
            curvature_threshold,
            sharpness,
            chip_scale,
            chip_threshold,
            seed,
        } => {
            h.write_u8(3)
                .write_f32(*curvature_threshold)
                .write_f32(*sharpness)
                .write_f32(*chip_scale)
                .write_f32(*chip_threshold)
                .write_u32(*seed);
        }
        SmartMask::RecessGrime {
            ao_weight,
            curvature_weight,
            contrast,
            breakup_scale,
            seed,
        } => {
            h.write_u8(4)
                .write_f32(*ao_weight)
                .write_f32(*curvature_weight)
                .write_f32(*contrast)
                .write_f32(*breakup_scale)
                .write_u32(*seed);
        }
        SmartMask::TopDust {
            normal_threshold,
            sharpness,
            breakup_scale,
            seed,
        } => {
            h.write_u8(5)
                .write_f32(*normal_threshold)
                .write_f32(*sharpness)
                .write_f32(*breakup_scale)
                .write_u32(*seed);
        }
        SmartMask::SubsurfaceThin {
            max_thickness,
            softness,
        } => {
            h.write_u8(6).write_f32(*max_thickness).write_f32(*softness);
        }
        SmartMask::TriplanarNoise {
            scale,
            blend_sharpness,
            octaves,
            seed,
        } => {
            h.write_u8(7)
                .write_f32(*scale)
                .write_f32(*blend_sharpness)
                .write_u32(*octaves)
                .write_u32(*seed);
        }
        SmartMask::FabricWeave {
            warp_scale,
            weft_scale,
            thread_contrast,
        } => {
            h.write_u8(8)
                .write_f32(*warp_scale)
                .write_f32(*weft_scale)
                .write_f32(*thread_contrast);
        }
        SmartMask::Decal {
            center,
            size,
            rotation_rad,
            edge_hardness,
        } => {
            h.write_u8(9)
                .write_f32(center[0])
                .write_f32(center[1])
                .write_f32(size[0])
                .write_f32(size[1])
                .write_f32(*rotation_rad)
                .write_f32(*edge_hardness);
        }
        SmartMask::HeightBand {
            min_y,
            max_y,
            softness,
        } => {
            h.write_u8(10)
                .write_f32(*min_y)
                .write_f32(*max_y)
                .write_f32(*softness);
        }
        SmartMask::Invert(inner) => {
            h.write_u8(11);
            hash_smart_mask(h, inner);
        }
        SmartMask::Multiply(a, b) => {
            h.write_u8(12);
            hash_smart_mask(h, a);
            hash_smart_mask(h, b);
        }
        SmartMask::Max(a, b) => {
            h.write_u8(13);
            hash_smart_mask(h, a);
            hash_smart_mask(h, b);
        }
        SmartMask::Cavity {
            ao_weight,
            curvature_weight,
            contrast,
        } => {
            h.write_u8(14)
                .write_f32(*ao_weight)
                .write_f32(*curvature_weight)
                .write_f32(*contrast);
        }
        SmartMask::Convexity {
            threshold,
            sharpness,
        } => {
            h.write_u8(15).write_f32(*threshold).write_f32(*sharpness);
        }
        SmartMask::Concavity {
            threshold,
            sharpness,
        } => {
            h.write_u8(16).write_f32(*threshold).write_f32(*sharpness);
        }
        SmartMask::Occlusion { contrast } => {
            h.write_u8(17).write_f32(*contrast);
        }
        SmartMask::HeightGradient { from_y, to_y } => {
            h.write_u8(18).write_f32(*from_y).write_f32(*to_y);
        }
        SmartMask::Voronoi {
            scale,
            jitter,
            edges,
            seed,
        } => {
            h.write_u8(19)
                .write_f32(*scale)
                .write_f32(*jitter)
                .write_bool(*edges)
                .write_u32(*seed);
        }
        SmartMask::Streaks {
            scale,
            stretch,
            seed,
        } => {
            h.write_u8(20)
                .write_f32(*scale)
                .write_f32(*stretch)
                .write_u32(*seed);
        }
        SmartMask::Add(a, b) => {
            h.write_u8(21);
            hash_smart_mask(h, a);
            hash_smart_mask(h, b);
        }
        SmartMask::Subtract(a, b) => {
            h.write_u8(22);
            hash_smart_mask(h, a);
            hash_smart_mask(h, b);
        }
        SmartMask::Min(a, b) => {
            h.write_u8(23);
            hash_smart_mask(h, a);
            hash_smart_mask(h, b);
        }
        SmartMask::Levels {
            input,
            low,
            high,
            gamma,
        } => {
            h.write_u8(24)
                .write_f32(*low)
                .write_f32(*high)
                .write_f32(*gamma);
            hash_smart_mask(h, input);
        }
        SmartMask::Breakup {
            input,
            scale,
            amount,
            seed,
        } => {
            h.write_u8(25)
                .write_f32(*scale)
                .write_f32(*amount)
                .write_u32(*seed);
            hash_smart_mask(h, input);
        }
    }
}

fn hash_material_spec(h: &mut HashBuilder, spec: &MaterialStageSpec) {
    h.write_str(&spec.preset_name)
        .write_u64(spec.revision_tag)
        .write_usize(spec.params.len());
    for (k, &v) in &spec.params {
        h.write_str(k).write_f32(v);
    }
    h.write_usize(spec.colors.len());
    for (k, &[r, g, b]) in &spec.colors {
        h.write_str(k).write_f32(r).write_f32(g).write_f32(b);
    }
}

fn hash_rig_spec(h: &mut HashBuilder, spec: &RigStageSpec) {
    h.write_bool(spec.enabled)
        .write_str(&spec.template_name)
        .write_f32(spec.scale)
        .write_u64(spec.revision_tag);
}

fn hash_lod_spec(h: &mut HashBuilder, spec: &LodStageSpec) {
    h.write_usize(spec.ratios.len());
    for &r in &spec.ratios {
        h.write_f32(r);
    }
    h.write_usize(spec.distances.len());
    for &d in &spec.distances {
        h.write_f32(d);
    }
    h.write_bool(spec.preserve_material_boundaries)
        .write_bool(spec.preserve_uv_seams);
}

// =============================================================================
// 3. Stage Payloads, Cache, Executor Trait & Pipeline Orchestrator
// =============================================================================

/// Indexed triangle mesh artifact exchanged between geometry, retopo, bake, rig,
/// and LOD stages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshArtifact {
    /// Per-vertex 3D positions in mesh/world space.
    pub positions: Vec<Vec3>,
    /// Per-vertex unit shading normals.
    pub normals: Vec<Vec3>,
    /// Per-vertex texture coordinates in normalized UV space.
    pub uvs: Vec<[f32; 2]>,
    /// Flattened counter-clockwise triangle indices (`indices.len() == 3 * triangle_count`).
    pub indices: Vec<u32>,
    /// Per-triangle material slot ID (`triangle_materials.len() == triangle_count`).
    pub triangle_materials: Vec<u32>,
}

impl MeshArtifact {
    /// Returns the number of triangles in this mesh.
    #[inline]
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Returns the number of vertices in this mesh.
    #[inline]
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Converts an SDF [`ExtractedMesh`] into a [`MeshArtifact`], generating
    /// deterministic spherical UVs and optional per-triangle material IDs from `field`.
    pub fn from_extracted_mesh(mesh: &ExtractedMesh, field: Option<&SdfField>) -> Self {
        let center = mesh
            .bounds()
            .map(|[min_p, max_p]| (min_p + max_p) * 0.5)
            .unwrap_or(Vec3::ZERO);

        let uvs = mesh
            .positions
            .iter()
            .map(|&p| spherical_uv(p - center))
            .collect();

        let normals = if mesh.normals.len() == mesh.positions.len() {
            mesh.normals.clone()
        } else {
            vec![Vec3::Y; mesh.positions.len()]
        };

        let tri_count = mesh.triangle_count();
        let mut triangle_materials = Vec::with_capacity(tri_count);
        if let Some(sdf) = field {
            for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
                let pa = mesh
                    .positions
                    .get(a as usize)
                    .copied()
                    .unwrap_or(Vec3::ZERO);
                let pb = mesh
                    .positions
                    .get(b as usize)
                    .copied()
                    .unwrap_or(Vec3::ZERO);
                let pc = mesh
                    .positions
                    .get(c as usize)
                    .copied()
                    .unwrap_or(Vec3::ZERO);
                let centroid = (pa + pb + pc) * (1.0 / 3.0);
                triangle_materials.push(sdf.evaluate_material(centroid));
            }
        } else {
            triangle_materials.resize(tri_count, 0);
        }

        Self {
            positions: mesh.positions.clone(),
            normals,
            uvs,
            indices: mesh.indices.clone(),
            triangle_materials,
        }
    }

    /// Converts a [`RenderTriMesh`] produced by [`HalfEdgeMesh::to_render_triangles`]
    /// directly into a [`MeshArtifact`].
    pub fn from_render_tri_mesh(mesh: RenderTriMesh) -> Self {
        Self {
            positions: mesh.positions,
            normals: mesh.normals,
            uvs: mesh.uvs,
            indices: mesh.indices,
            triangle_materials: mesh.triangle_materials,
        }
    }

    /// Converts a [`SkinnedSimplifiedMesh`] back into a [`MeshArtifact`].
    pub fn from_skinned_simplified(mesh: SkinnedSimplifiedMesh) -> Self {
        Self {
            positions: mesh.positions,
            normals: mesh.normals,
            uvs: mesh.uvs,
            indices: mesh.indices,
            triangle_materials: mesh.triangle_materials,
        }
    }

    /// Converts this mesh into an unskinned [`SkinnedMeshInput`] preserving normals,
    /// UVs, and per-triangle material slots.
    pub fn to_skinned_mesh_input(&self) -> SkinnedMeshInput {
        SkinnedMeshInput {
            positions: self.positions.clone(),
            normals: self.normals.clone(),
            uvs: self.uvs.clone(),
            indices: self.indices.clone(),
            skin: Vec::new(),
            triangle_materials: self.triangle_materials.clone(),
            morph_targets: Vec::new(),
        }
    }

    /// Converts this [`MeshArtifact`] into a [`BakeTriMesh`] for retopology, UV
    /// unwrapping, and high-to-low ray baking.
    pub fn to_bake_tri_mesh(&self) -> BakeTriMesh {
        BakeTriMesh {
            positions: self.positions.clone(),
            normals: self.normals.clone(),
            uvs: self.uvs.clone(),
            indices: self.indices.clone(),
            triangle_materials: self.triangle_materials.clone(),
        }
    }

    /// Converts a [`BakeTriMesh`] back into a [`MeshArtifact`].
    pub fn from_bake_tri_mesh(mesh: BakeTriMesh) -> Self {
        Self {
            positions: mesh.positions,
            normals: mesh.normals,
            uvs: mesh.uvs,
            indices: mesh.indices,
            triangle_materials: mesh.triangle_materials,
        }
    }
}

/// Rigging, skinning, and corrective shape output from [`StageKind::RigAndCorrectives`].
#[derive(Clone, Debug, PartialEq)]
pub struct RigArtifact {
    /// Total number of joints in the generated skeleton.
    pub bone_count: usize,
    /// Total number of morph/corrective blendshapes bound to the mesh.
    pub morph_count: usize,
    /// Skinned mesh input ready for [`StageKind::SkinAwareLods`].
    pub skin_input: SkinnedMeshInput,
    /// Live rigged [`Character`] preserved for binding cooked PBR textures during
    /// [`StageKind::GlbPackage`].
    pub character: Option<Character>,
    /// Optional pre-packaged rigged character `.glb` bytes.
    pub character_glb: Option<Vec<u8>>,
}

/// Typed stage output payload stored inside [`PipelineCache`].
#[derive(Clone, Debug)]
pub enum StagePayload {
    /// Output of [`StageKind::SourceGeometry`].
    SourceGeometry(MeshArtifact),
    /// Output of [`StageKind::RetopoAndUv`].
    RetopoAndUv(MeshArtifact),
    /// Output of [`StageKind::HighToLowBake`].
    HighToLowBake(Option<Box<BakeStageResult>>),
    /// Output of [`StageKind::MaterialCook`].
    MaterialCook(Option<BakedPbrMaps>),
    /// Output of [`StageKind::RigAndCorrectives`].
    RigAndCorrectives(Option<Box<RigArtifact>>),
    /// Output of [`StageKind::SkinAwareLods`].
    SkinAwareLods(SkinnedLodChain),
    /// Output of [`StageKind::GlbPackage`].
    GlbPackage(Option<Vec<u8>>),
}

impl StagePayload {
    /// Returns the [`StageKind`] corresponding to this payload variant.
    pub const fn kind(&self) -> StageKind {
        match self {
            Self::SourceGeometry(_) => StageKind::SourceGeometry,
            Self::RetopoAndUv(_) => StageKind::RetopoAndUv,
            Self::HighToLowBake { .. } => StageKind::HighToLowBake,
            Self::MaterialCook(_) => StageKind::MaterialCook,
            Self::RigAndCorrectives(_) => StageKind::RigAndCorrectives,
            Self::SkinAwareLods(_) => StageKind::SkinAwareLods,
            Self::GlbPackage(_) => StageKind::GlbPackage,
        }
    }
}

/// Execution telemetry for one stage during a compilation run.
#[derive(Clone, Debug, PartialEq)]
pub struct StageRunRecord {
    /// Pipeline stage that was resolved.
    pub stage: StageKind,
    /// Deterministic content hash computed for this stage.
    pub hash: StageHash,
    /// `true` if the stage output was served directly from [`PipelineCache`].
    pub cached: bool,
    /// Wall-clock execution duration in milliseconds (`0.0` on cache hit).
    pub duration_ms: f64,
}

/// Summary report describing every stage evaluated or reused during
/// [`AssetPipeline::compile`].
#[derive(Clone, Debug, PartialEq)]
pub struct CompileReport {
    /// Name of the compiled [`AssetRecipe`].
    pub recipe_name: String,
    /// Ordered per-stage execution records matching [`StageKind::ALL_ORDERED`].
    pub stages: Vec<StageRunRecord>,
    /// Triangle count of the high-poly source mesh.
    pub high_poly_triangles: usize,
    /// Triangle count of the retopologized low-poly mesh.
    pub low_poly_triangles: usize,
    /// Triangle count of each generated LOD level from finest to coarsest.
    pub lod_triangle_counts: Vec<usize>,
}

impl CompileReport {
    /// Returns all stages that were freshly executed (cache misses) in order.
    pub fn stages_executed(&self) -> Vec<StageKind> {
        self.stages
            .iter()
            .filter(|rec| !rec.cached)
            .map(|rec| rec.stage)
            .collect()
    }

    /// Returns all stages that were reused from cache (cache hits) in order.
    pub fn stages_cached(&self) -> Vec<StageKind> {
        self.stages
            .iter()
            .filter(|rec| rec.cached)
            .map(|rec| rec.stage)
            .collect()
    }

    /// Returns the total wall-clock compilation time across all stages in milliseconds.
    pub fn total_duration_ms(&self) -> f64 {
        self.stages.iter().map(|rec| rec.duration_ms).sum()
    }
}

/// Complete compiled output returned by [`AssetPipeline::compile`].
#[derive(Clone, Debug)]
pub struct CompiledAsset {
    /// Asset name copied from the compiled [`AssetRecipe`].
    pub name: String,
    /// High-resolution source geometry artifact.
    pub high_poly: MeshArtifact,
    /// Low-poly UV-mapped geometry artifact.
    pub low_poly: MeshArtifact,
    /// Pre-baked mesh geometry masks, if produced by [`StageKind::HighToLowBake`].
    pub geometry_masks: Option<GeometryMasks>,
    /// Full high-to-low bake maps, present when [`BakeStageSpec::export_detail_maps`] is true.
    /// Shared with the bake-stage cache so export does not duplicate the atlas.
    pub detail_maps: Option<Arc<crate::bake::BakedMeshMaps>>,
    /// Cooked procedural PBR textures, if produced by [`StageKind::MaterialCook`].
    pub baked_pbr: Option<BakedPbrMaps>,
    /// Rigging and skinning artifact, if produced by [`StageKind::RigAndCorrectives`].
    pub rig: Option<RigArtifact>,
    /// Multi-resolution skin-, seam-, and material-aware LOD chain.
    pub lod_chain: SkinnedLodChain,
    /// Binary glTF 2.0 (`.glb`) payload, if produced by [`StageKind::GlbPackage`].
    pub glb_bytes: Option<Vec<u8>>,
    /// Per-stage cache/execution report and triangle counts.
    pub report: CompileReport,
}

impl CompiledAsset {
    /// Builds a self-contained [`StreamingAssetBundle`] containing automatic
    /// physics collision proxies from [`Self::low_poly`], per-LOD Forsyth
    /// vertex-cache ACMR telemetry across [`Self::lod_chain`], runtime
    /// [`PbrSurfaceHints`], and per-LOD binary glTF 2.0 (`.glb`) payloads.
    pub fn to_streaming_bundle(
        &self,
        proxy_config: &ProxyBuildConfig,
        pbr_hints: PbrSurfaceHints,
    ) -> StreamingAssetBundle {
        const STREAMING_CACHE_SIZE: usize = 32;

        let collision_proxy = CollisionProxy::from_mesh(
            &self.low_poly.positions,
            &self.low_poly.indices,
            proxy_config,
        );
        let bounds = collision_proxy.bounds;
        let extensions = PbrExtensions::from(pbr_hints);
        let encoded_pbr = self
            .baked_pbr
            .as_ref()
            .and_then(|pbr| encode_pbr_pngs(pbr).ok());
        let decoded_texture_bytes = self.baked_pbr.as_ref().map_or(0, |pbr| {
            let normal_bytes = if pbr.height_field.is_empty() {
                0
            } else {
                (pbr.width as usize)
                    .saturating_mul(pbr.height as usize)
                    .saturating_mul(4)
            };
            pbr.albedo_rgba8
                .len()
                .saturating_add(pbr.metallic_roughness_rgba8.len())
                .saturating_add(normal_bytes)
        });
        let rigged_character = self.rig.as_ref().and_then(|r| r.character.as_ref());

        let mut lods = Vec::with_capacity(self.lod_chain.levels().len());
        let mut lod_glbs = Vec::with_capacity(self.lod_chain.levels().len());

        for (lod_index, level) in self.lod_chain.levels().iter().enumerate() {
            let mesh = &level.mesh;
            let vertex_count = mesh.positions.len();
            let triangle_count = mesh.triangle_count();
            let acmr_before = compute_acmr(&mesh.indices, STREAMING_CACHE_SIZE);
            let optimized = optimize_vertex_cache(&mesh.indices, vertex_count);
            let acmr_after = compute_acmr(&optimized, STREAMING_CACHE_SIZE);

            let lod_name = if lod_index == 0 {
                self.name.clone()
            } else {
                format!("{}_lod{lod_index}", self.name)
            };

            let lod_glb = if let Some(character) = rigged_character {
                let reuse_lod0 = lod_index == 0
                    && self.glb_bytes.as_ref().is_some_and(|b| !b.is_empty())
                    && (extensions.is_default()
                        || character
                            .materials
                            .first()
                            .is_some_and(|m| m.extensions == extensions));
                if reuse_lod0 {
                    self.glb_bytes.clone().unwrap_or_default()
                } else if !mesh.skin.is_empty() {
                    package_rigged_lod_glb(
                        &lod_name,
                        character,
                        mesh,
                        encoded_pbr.as_ref(),
                        extensions,
                    )
                    .unwrap_or_default()
                } else {
                    package_unrigged_lod_glb(&lod_name, mesh, encoded_pbr.as_ref(), extensions)
                        .unwrap_or_default()
                }
            } else {
                package_unrigged_lod_glb(&lod_name, mesh, encoded_pbr.as_ref(), extensions)
                    .unwrap_or_default()
            };

            // Base vertex stride: POSITION (12) + NORMAL (12) + UV (8) + TANGENT (16) = 48 B.
            // Optional skinning adds JOINTS_0 (8) + WEIGHTS_0 (16) = 24 B.
            let vertex_stride = 48usize + if mesh.skin.is_empty() { 0 } else { 24 };
            let morph_bytes = mesh.morph_targets.len() * vertex_count * 24;
            let index_bytes = triangle_count * 3 * std::mem::size_of::<u32>();
            let geometry_bytes = vertex_count * vertex_stride + morph_bytes + index_bytes;
            let estimated_bytes = geometry_bytes
                .saturating_add(decoded_texture_bytes)
                .saturating_add(lod_glb.len());

            let max_distance = if level.max_distance.is_finite() {
                level.max_distance
            } else {
                1.0e9
            };

            lods.push(StreamingLodEntry {
                lod_index,
                max_distance,
                triangle_count,
                vertex_count,
                estimated_bytes,
                acmr_before,
                acmr_after,
            });
            lod_glbs.push(lod_glb);
        }

        let glb_bytes = lod_glbs
            .first()
            .filter(|b| !b.is_empty())
            .cloned()
            .or_else(|| self.glb_bytes.clone());

        StreamingAssetBundle {
            name: self.name.clone(),
            bounds,
            collision_proxy,
            lods,
            pbr_hints,
            glb_bytes,
            lod_glbs,
        }
    }
}

/// Content-addressed stage cache keyed by `(StageKind, StageHash)`.
#[derive(Clone, Debug, Default)]
pub struct PipelineCache {
    entries: BTreeMap<(StageKind, StageHash), StagePayload>,
}

impl PipelineCache {
    /// Creates an empty [`PipelineCache`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the total number of cached stage entries across all stages.
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// Removes every entry from the cache.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Evicts all cached entries belonging to `stage`.
    pub fn invalidate(&mut self, stage: StageKind) {
        self.entries.retain(|&(k, _), _| k != stage);
    }

    /// Returns `true` if a cached payload exists for `(stage, hash)`.
    pub fn contains(&self, stage: StageKind, hash: StageHash) -> bool {
        self.entries.contains_key(&(stage, hash))
    }

    /// Looks up a cached [`StagePayload`] by `(stage, hash)`.
    pub fn get(&self, stage: StageKind, hash: StageHash) -> Option<&StagePayload> {
        self.entries.get(&(stage, hash))
    }

    /// Inserts or replaces a cached [`StagePayload`] under `(stage, hash)`.
    pub fn insert(&mut self, stage: StageKind, hash: StageHash, payload: StagePayload) {
        self.entries.insert((stage, hash), payload);
    }
}

/// Pluggable execution backend for the 7 stages of [`AssetPipeline`].
///
/// Built-in default implementations cover [`Self::run_source_geometry`] (via
/// `sdf_sculpt` and `poly_edit`), [`Self::run_retopo_uv`] (via QEM
/// decimation), [`Self::run_skin_aware_lods`] (via [`SkinnedLodChain`]), and
/// [`Self::run_glb_package`] (via [`SimplifiedMesh::to_glb`]). Downstream
/// integrations override [`Self::run_retopo_uv`], [`Self::run_high_to_low_bake`],
/// [`Self::run_material_cook`], [`Self::run_rig_and_correctives`], and
/// [`Self::run_glb_package`] to wire full UV unwrapping, raycast baking, smart
/// materials, and creature rigging.
pub trait PipelineStageExecutor {
    /// Evaluates [`StageKind::SourceGeometry`] from `source`.
    fn run_source_geometry(&self, source: &GeometrySource) -> Result<MeshArtifact, String> {
        evaluate_source_geometry(source)
    }

    /// Evaluates [`StageKind::RetopoAndUv`] from `high_poly` and `spec`.
    fn run_retopo_uv(
        &self,
        high_poly: &MeshArtifact,
        spec: &RetopoStageSpec,
    ) -> Result<MeshArtifact, String> {
        if !spec.enabled
            || spec.target_triangles == 0
            || high_poly.triangle_count() <= spec.target_triangles
        {
            return Ok(high_poly.clone());
        }
        let target_ratio =
            (spec.target_triangles as f32 / high_poly.triangle_count() as f32).clamp(0.01, 1.0);
        let input = high_poly.to_skinned_mesh_input();
        let opts = SkinnedSimplifyOptions {
            base: SimplifyOptions {
                target_ratio,
                ..SimplifyOptions::default()
            },
            ..SkinnedSimplifyOptions::default()
        };
        let simplified = simplify_skinned_mesh(&input, &opts);
        if simplified.triangle_count() == 0 {
            return Ok(high_poly.clone());
        }
        Ok(MeshArtifact::from_skinned_simplified(simplified))
    }

    /// Evaluates [`StageKind::HighToLowBake`] between `high_poly` and `low_poly`.
    fn run_high_to_low_bake(
        &self,
        _high_poly: &MeshArtifact,
        _low_poly: &MeshArtifact,
        _spec: &BakeStageSpec,
    ) -> Result<Option<GeometryMasks>, String> {
        Ok(None)
    }

    /// Evaluates high-to-low bake and retains full maps when the executor can.
    fn run_high_to_low_bake_result(
        &self,
        high_poly: &MeshArtifact,
        low_poly: &MeshArtifact,
        spec: &BakeStageSpec,
    ) -> Result<Option<BakeStageResult>, String> {
        Ok(self
            .run_high_to_low_bake(high_poly, low_poly, spec)?
            .map(|masks| BakeStageResult { maps: None, masks }))
    }

    /// Evaluates [`StageKind::MaterialCook`] using optional pre-baked `masks`.
    fn run_material_cook(
        &self,
        _masks: Option<&GeometryMasks>,
        _spec: &MaterialStageSpec,
    ) -> Result<Option<BakedPbrMaps>, String> {
        Ok(None)
    }

    /// Cooks materials for a full recipe, including optional per-region slots.
    fn run_material_cook_recipe(
        &self,
        masks: Option<&GeometryMasks>,
        recipe: &AssetRecipe,
        bake: Option<&BakeStageResult>,
    ) -> Result<Option<BakedPbrMaps>, String> {
        let _ = bake;
        self.run_material_cook(masks, &recipe.material)
    }

    /// Evaluates [`StageKind::RigAndCorrectives`] on `low_poly`.
    fn run_rig_and_correctives(
        &self,
        _low_poly: &MeshArtifact,
        _spec: &RigStageSpec,
    ) -> Result<Option<RigArtifact>, String> {
        Ok(None)
    }

    /// Evaluates [`StageKind::SkinAwareLods`] using `rig`'s skinned mesh when
    /// available or `low_poly` otherwise.
    fn run_skin_aware_lods(
        &self,
        low_poly: &MeshArtifact,
        rig: Option<&RigArtifact>,
        spec: &LodStageSpec,
    ) -> Result<SkinnedLodChain, String> {
        let fallback_input;
        let skin_input = match rig {
            Some(rig_artifact) if !rig_artifact.skin_input.indices.is_empty() => {
                &rig_artifact.skin_input
            }
            _ => {
                fallback_input = low_poly.to_skinned_mesh_input();
                &fallback_input
            }
        };

        let opts = SkinnedSimplifyOptions {
            base: SimplifyOptions::default(),
            preserve_material_boundaries: spec.preserve_material_boundaries,
            preserve_uv_seams: spec.preserve_uv_seams,
            ..SkinnedSimplifyOptions::default()
        };

        Ok(SkinnedLodChain::generate(
            skin_input,
            &spec.ratios,
            &spec.distances,
            &opts,
        ))
    }

    /// Evaluates [`StageKind::GlbPackage`] from the generated LOD chain, baked
    /// PBR maps, and optional rig artifact.
    fn run_glb_package(
        &self,
        recipe_name: &str,
        lod_chain: &SkinnedLodChain,
        baked_pbr: Option<&BakedPbrMaps>,
        rig: Option<&RigArtifact>,
    ) -> Result<Option<Vec<u8>>, String> {
        if let Some(character) = rig.and_then(|r| r.character.as_ref()) {
            if let Some(pbr) = baked_pbr {
                let encoded = encode_pbr_pngs(pbr)?;
                let maps = Maps {
                    color: Some(Picture::new(encoded.albedo_png)?),
                    bumps: encoded.normal_png.map(Picture::new).transpose()?,
                    surface: Some(Picture::new(encoded.surface_png)?),
                    ..Maps::default()
                };
                let mut rigged = character.clone();
                if rigged.materials.is_empty() {
                    rigged
                        .materials
                        .push(Material::new(recipe_name, Color::WHITE));
                }
                let mat = &mut rigged.materials[0];
                mat.color = Color::WHITE;
                mat.metallic = 1.0;
                mat.roughness = 1.0;
                mat.maps = maps;
                let glb = rigged.to_glb()?;
                return Ok((!glb.is_empty()).then_some(glb));
            }
            if let Some(bytes) = rig
                .and_then(|r| r.character_glb.as_ref())
                .filter(|b| !b.is_empty())
            {
                return Ok(Some(bytes.clone()));
            }
            let glb = character.to_glb()?;
            return Ok((!glb.is_empty()).then_some(glb));
        }

        if let Some(bytes) = rig
            .and_then(|r| r.character_glb.as_ref())
            .filter(|b| !b.is_empty())
        {
            return Ok(Some(bytes.clone()));
        }

        let Some(lod0) = lod_chain.levels().first() else {
            return Ok(None);
        };
        if lod0.mesh.triangle_count() == 0 {
            return Ok(None);
        }

        if let Some(pbr) = baked_pbr {
            let bytes = package_unrigged_textured_glb(
                recipe_name,
                &lod0.mesh,
                pbr,
                PbrExtensions::default(),
            )?;
            return Ok((!bytes.is_empty()).then_some(bytes));
        }

        let simplified = SimplifiedMesh {
            positions: lod0.mesh.positions.iter().map(|p| p.to_array()).collect(),
            normals: lod0.mesh.normals.iter().map(|n| n.to_array()).collect(),
            uvs: lod0.mesh.uvs.clone(),
            indices: lod0.mesh.indices.clone(),
        };
        let bytes = simplified.to_glb(recipe_name, Color::WHITE, Look::default());
        Ok((!bytes.is_empty()).then_some(bytes))
    }

    /// Packages a GLB and, when bake maps are present, writes sculpt normals.
    fn run_glb_package_with_maps(
        &self,
        recipe_name: &str,
        lod_chain: &SkinnedLodChain,
        baked_pbr: Option<&BakedPbrMaps>,
        rig: Option<&RigArtifact>,
        bake_maps: Option<&BakedMeshMaps>,
    ) -> Result<Option<Vec<u8>>, String> {
        let _ = bake_maps;
        self.run_glb_package(recipe_name, lod_chain, baked_pbr, rig)
    }
}

/// Default [`PipelineStageExecutor`] backed by `sdf_sculpt`, `poly_edit`,
/// QEM decimation, [`SkinnedLodChain`], and binary glTF 2.0 packaging.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuiltinGeometryExecutor;

impl PipelineStageExecutor for BuiltinGeometryExecutor {}

/// End-to-end production [`PipelineStageExecutor`] wiring all 7 stages across
/// `sdf_sculpt`, `poly_edit`, `bake`, `material_stack`, `creature`, and
/// [`SkinnedLodChain`].
///
/// Use [`FullPipelineExecutor::default`] for preset-driven compilation directly
/// from an [`AssetRecipe`], or attach custom [`MaterialStack`],
/// [`SkeletonTemplate`], [`AnatomyAttachment`], [`CorrectiveShapeSpec`],
/// [`GuideCurve`], and [`DensityMask`] overrides via builder methods.
#[derive(Clone, Debug, Default)]
pub struct FullPipelineExecutor {
    /// Optional explicit smart-material stack overriding [`MaterialStageSpec::preset_name`].
    pub material_stack: Option<MaterialStack>,
    /// Optional explicit skeleton template overriding [`RigStageSpec::template_name`].
    pub skeleton_override: Option<SkeletonTemplate>,
    /// Modular procedural attachments (horns, fangs, claws, armor plates, wings).
    pub attachments: Vec<AnatomyAttachment>,
    /// Pose-space corrective joint shape specifications.
    pub corrective_shapes: Vec<CorrectiveShapeSpec>,
    /// Material palette forwarded to [`CreatureBuilder`].
    pub materials: Vec<CreatureMaterialSpec>,
    /// Automatic skeletal weight binding settings.
    pub skin_bind: SkinBindConfig,
    /// Optional feature guide curves passed to [`auto_retopologize`].
    pub retopo_guides: Vec<GuideCurve>,
    /// Optional hero density masks passed to [`auto_retopologize`].
    pub retopo_density_masks: Vec<DensityMask>,
    /// Optional explicit UV seam vertex-index pairs passed to [`unwrap_and_pack_uvs`].
    pub explicit_uv_seams: Vec<(u32, u32)>,
}

impl FullPipelineExecutor {
    /// Creates a new [`FullPipelineExecutor`] with preset-driven defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Overrides the smart-material layer stack used during [`StageKind::MaterialCook`].
    #[must_use]
    pub fn with_material_stack(mut self, stack: MaterialStack) -> Self {
        self.material_stack = Some(stack);
        self
    }

    /// Overrides the skeleton hierarchy used during [`StageKind::RigAndCorrectives`].
    #[must_use]
    pub fn with_skeleton(mut self, skeleton: SkeletonTemplate) -> Self {
        self.skeleton_override = Some(skeleton);
        self
    }

    /// Appends a procedural anatomy or armor attachment to [`StageKind::RigAndCorrectives`].
    #[must_use]
    pub fn with_attachment(mut self, attachment: AnatomyAttachment) -> Self {
        self.attachments.push(attachment);
        self
    }

    /// Appends a pose-space corrective joint shape to [`StageKind::RigAndCorrectives`].
    #[must_use]
    pub fn with_corrective_shape(mut self, corrective: CorrectiveShapeSpec) -> Self {
        self.corrective_shapes.push(corrective);
        self
    }

    /// Appends a material entry for the rigged [`Character`] export.
    #[must_use]
    pub fn with_material(mut self, material: CreatureMaterialSpec) -> Self {
        self.materials.push(material);
        self
    }

    /// Configures automatic skeletal skinning parameters.
    #[must_use]
    pub fn with_skin_bind(mut self, skin_bind: SkinBindConfig) -> Self {
        self.skin_bind = skin_bind;
        self
    }

    /// Adds a feature guide curve protecting key loops during [`StageKind::RetopoAndUv`].
    #[must_use]
    pub fn with_retopo_guide(mut self, guide: GuideCurve) -> Self {
        self.retopo_guides.push(guide);
        self
    }

    /// Adds a spatial density mask protecting hero regions during [`StageKind::RetopoAndUv`].
    #[must_use]
    pub fn with_density_mask(mut self, mask: DensityMask) -> Self {
        self.retopo_density_masks.push(mask);
        self
    }

    /// Sets explicit UV seam edges for [`StageKind::RetopoAndUv`].
    #[must_use]
    pub fn with_explicit_seams(mut self, seams: Vec<(u32, u32)>) -> Self {
        self.explicit_uv_seams = seams;
        self
    }
}

impl PipelineStageExecutor for FullPipelineExecutor {
    fn run_retopo_uv(
        &self,
        high_poly: &MeshArtifact,
        spec: &RetopoStageSpec,
    ) -> Result<MeshArtifact, String> {
        let mut working = high_poly.to_bake_tri_mesh();
        if spec.enabled
            && spec.target_triangles > 0
            && working.triangle_count() > spec.target_triangles
        {
            let retopo_cfg = RetopoConfig {
                target_triangle_count: spec.target_triangles,
                guide_curves: self.retopo_guides.clone(),
                density_masks: self.retopo_density_masks.clone(),
                relax_iterations: 2,
                preserve_material_boundaries: true,
            };
            working = auto_retopologize(&working, &retopo_cfg)?.mesh;
        }

        let uv_cfg = UvUnwrapConfig {
            angle_threshold_deg: spec.uv_angle_threshold_deg,
            gutter_px: spec.uv_gutter_px,
            atlas_size: spec.uv_atlas_size.max(32),
            split_by_material: true,
        };
        let unwrapped = unwrap_and_pack_uvs(&working, &self.explicit_uv_seams, &uv_cfg)?;
        Ok(MeshArtifact::from_bake_tri_mesh(unwrapped.mesh))
    }

    fn run_high_to_low_bake(
        &self,
        high_poly: &MeshArtifact,
        low_poly: &MeshArtifact,
        spec: &BakeStageSpec,
    ) -> Result<Option<GeometryMasks>, String> {
        if !spec.enabled {
            // No high-to-low bake: still give material cook mesh-derived
            // curvature, occlusion, and world frames so cavity/edge masks work.
            let low_mesh = low_poly.to_bake_tri_mesh();
            return Ok(Some(crate::bake::geometry_masks_from_mesh(
                &low_mesh,
                spec.texture_width.max(1),
                spec.texture_height.max(1),
                spec.dilation_px,
            )));
        }

        let high_mesh = high_poly.to_bake_tri_mesh();
        let low_mesh = low_poly.to_bake_tri_mesh();
        let bake_cfg = BakeConfig {
            width: spec.texture_width.max(1),
            height: spec.texture_height.max(1),
            cage_offset: spec.cage_offset,
            max_ray_distance: spec.max_ray_distance,
            ao_samples: spec.ao_samples,
            ao_max_distance: BakeConfig::default().ao_max_distance,
            thickness_samples: spec.thickness_samples,
            thickness_max_distance: BakeConfig::default().thickness_max_distance,
            dilation_px: spec.dilation_px,
        };
        let quality = BakeQualityOptions {
            base: bake_cfg,
            supersample: spec.supersample.max(1),
            tile_size: spec.tile_size,
            memory_budget_bytes: spec.memory_budget_bytes,
        };
        let baked = bake_high_to_low_with_options(&high_mesh, &low_mesh, &quality)?;
        Ok(Some(baked.to_geometry_masks()))
    }

    fn run_high_to_low_bake_result(
        &self,
        high_poly: &MeshArtifact,
        low_poly: &MeshArtifact,
        spec: &BakeStageSpec,
    ) -> Result<Option<BakeStageResult>, String> {
        if !spec.enabled {
            return Ok(None);
        }
        let high_mesh = high_poly.to_bake_tri_mesh();
        let low_mesh = low_poly.to_bake_tri_mesh();
        let bake_cfg = BakeConfig {
            width: spec.texture_width.max(1),
            height: spec.texture_height.max(1),
            cage_offset: spec.cage_offset,
            max_ray_distance: spec.max_ray_distance,
            ao_samples: spec.ao_samples,
            ao_max_distance: BakeConfig::default().ao_max_distance,
            thickness_samples: spec.thickness_samples,
            thickness_max_distance: BakeConfig::default().thickness_max_distance,
            dilation_px: spec.dilation_px,
        };
        let quality = BakeQualityOptions {
            base: bake_cfg,
            supersample: spec.supersample.max(1),
            tile_size: spec.tile_size,
            memory_budget_bytes: spec.memory_budget_bytes,
        };
        let maps = bake_high_to_low_with_options(&high_mesh, &low_mesh, &quality)?;
        Ok(Some(BakeStageResult {
            masks: maps.to_geometry_masks(),
            maps: Some(Arc::new(maps)),
        }))
    }

    fn run_material_cook(
        &self,
        masks: Option<&GeometryMasks>,
        spec: &MaterialStageSpec,
    ) -> Result<Option<BakedPbrMaps>, String> {
        let stack = match &self.material_stack {
            Some(explicit) => explicit.clone(),
            None => resolve_material_stack(spec),
        };

        let (width, height, owned_fallback) = match masks {
            Some(m) => (m.width.max(1), m.height.max(1), None),
            None => {
                let w = spec
                    .params
                    .get("texture_width")
                    .copied()
                    .unwrap_or(64.0)
                    .clamp(4.0, 4096.0) as u32;
                let h = spec
                    .params
                    .get("texture_height")
                    .copied()
                    .unwrap_or(64.0)
                    .clamp(4.0, 4096.0) as u32;
                (w, h, Some(GeometryMasks::flat(w, h)))
            }
        };

        let effective_masks = masks
            .or(owned_fallback.as_ref())
            .ok_or_else(|| "missing geometry masks for material cook".to_string())?;
        let pbr = stack.bake(width, height, effective_masks)?;
        Ok(Some(pbr))
    }

    fn run_material_cook_recipe(
        &self,
        masks: Option<&GeometryMasks>,
        recipe: &AssetRecipe,
        bake: Option<&BakeStageResult>,
    ) -> Result<Option<BakedPbrMaps>, String> {
        if recipe.material_slots.is_empty() {
            return self.run_material_cook(masks, &recipe.material);
        }
        cook_material_slots(masks, &recipe.material, &recipe.material_slots, bake)
    }

    fn run_rig_and_correctives(
        &self,
        low_poly: &MeshArtifact,
        spec: &RigStageSpec,
    ) -> Result<Option<RigArtifact>, String> {
        if !spec.enabled {
            return Ok(None);
        }

        let skeleton = match &self.skeleton_override {
            Some(explicit) => explicit.clone(),
            None => resolve_skeleton_template(spec)?,
        };

        let base_mesh = CreatureBaseMesh {
            positions: low_poly.positions.clone(),
            normals: low_poly.normals.clone(),
            uvs: low_poly.uvs.iter().map(|&[u, v]| Vec2::new(u, v)).collect(),
            indices: low_poly.indices.clone(),
            triangle_materials: low_poly
                .triangle_materials
                .iter()
                .map(|&slot| slot as usize)
                .collect(),
        };

        let max_base_slot = base_mesh
            .triangle_materials
            .iter()
            .copied()
            .max()
            .unwrap_or(0);
        let max_att_slot = self
            .attachments
            .iter()
            .map(|a| a.material_slot)
            .max()
            .unwrap_or(0);
        let required_slots = max_base_slot.max(max_att_slot) + 1;

        let mut builder = CreatureBuilder::new(skeleton)
            .with_base_mesh(base_mesh)
            .with_skin_bind(self.skin_bind);
        for mat in &self.materials {
            builder = builder.with_material(mat.clone());
        }
        while builder.materials.len() < required_slots {
            let slot_idx = builder.materials.len();
            builder = builder.with_material(CreatureMaterialSpec::new(
                format!("Slot_{slot_idx}"),
                Color::WHITE,
                0.5,
                0.0,
            ));
        }
        for att in &self.attachments {
            builder = builder.with_attachment(att.clone());
        }
        for corr in &self.corrective_shapes {
            builder = builder.with_corrective_shape(corr.clone());
        }

        let character = builder.build()?;
        let bone_count = character.rig.bones().count();
        let morph_count = character.mesh.shapes.len();
        let skin_input = character_to_skinned_mesh_input(&character);
        let glb = character.to_glb()?;

        Ok(Some(RigArtifact {
            bone_count,
            morph_count,
            skin_input,
            character: Some(character),
            character_glb: (!glb.is_empty()).then_some(glb),
        }))
    }

    fn run_glb_package(
        &self,
        recipe_name: &str,
        lod_chain: &SkinnedLodChain,
        baked_pbr: Option<&BakedPbrMaps>,
        rig: Option<&RigArtifact>,
    ) -> Result<Option<Vec<u8>>, String> {
        self.run_glb_package_with_maps(recipe_name, lod_chain, baked_pbr, rig, None)
    }

    fn run_glb_package_with_maps(
        &self,
        recipe_name: &str,
        lod_chain: &SkinnedLodChain,
        baked_pbr: Option<&BakedPbrMaps>,
        rig: Option<&RigArtifact>,
        bake_maps: Option<&BakedMeshMaps>,
    ) -> Result<Option<Vec<u8>>, String> {
        let primary_ext = self
            .materials
            .first()
            .map(|m| m.extensions)
            .unwrap_or_default();
        if rig.is_none() {
            if let (Some(lod0), Some(pbr)) = (lod_chain.levels().first(), baked_pbr) {
                if lod0.mesh.triangle_count() > 0 {
                    let bytes = package_unrigged_textured_glb_with_sculpt_normals(
                        recipe_name,
                        &lod0.mesh,
                        pbr,
                        primary_ext,
                        bake_maps,
                    )?;
                    return Ok((!bytes.is_empty()).then_some(bytes));
                }
            }
        }
        BuiltinGeometryExecutor.run_glb_package(recipe_name, lod_chain, baked_pbr, rig)
    }
}

fn color_override(spec: &MaterialStageSpec, key: &str, fallback: LinearRgb) -> LinearRgb {
    spec.colors
        .get(key)
        .map(|&[r, g, b]| LinearRgb::new(r, g, b))
        .unwrap_or(fallback)
}

fn resolve_material_stack(spec: &MaterialStageSpec) -> MaterialStack {
    let mut stack = match spec.preset_name.as_str() {
        "worn_robot_armor" => MaterialStack::worn_robot_armor(
            color_override(spec, "paint", LinearRgb::new(0.22, 0.34, 0.44)),
            color_override(spec, "bare_steel", LinearRgb::new(0.76, 0.78, 0.80)),
            color_override(spec, "rust", LinearRgb::new(0.42, 0.17, 0.07)),
            color_override(spec, "grime", LinearRgb::new(0.10, 0.09, 0.08)),
            color_override(spec, "decal_accent", LinearRgb::new(0.86, 0.56, 0.10)),
        ),
        "organic_creature_hide" => MaterialStack::organic_creature_hide(
            color_override(spec, "base_skin", LinearRgb::new(0.28, 0.24, 0.20)),
            color_override(spec, "cavity_grime", LinearRgb::new(0.08, 0.07, 0.06)),
            color_override(spec, "subsurface_warm", LinearRgb::new(0.72, 0.28, 0.18)),
            color_override(spec, "ridge_wear", LinearRgb::new(0.46, 0.41, 0.34)),
        ),
        "tactical_woven_cloth" => MaterialStack::tactical_woven_cloth(
            color_override(spec, "fabric", LinearRgb::new(0.24, 0.26, 0.20)),
            color_override(spec, "wear_tint", LinearRgb::new(0.42, 0.40, 0.35)),
            color_override(spec, "mud", LinearRgb::new(0.14, 0.11, 0.08)),
        ),
        "cobalt_axle_mech" => MaterialStack::cobalt_axle_mech(
            color_override(spec, "cobalt", LinearRgb::new(0.08, 0.17, 0.36)),
            color_override(spec, "chamfer_steel", LinearRgb::new(0.74, 0.79, 0.86)),
            color_override(spec, "recess_soot", LinearRgb::new(0.04, 0.045, 0.055)),
            color_override(spec, "hub_tarnish", LinearRgb::new(0.28, 0.22, 0.16)),
            color_override(spec, "tread_dust", LinearRgb::new(0.32, 0.30, 0.27)),
        ),
        "ossified_brute_flesh" => MaterialStack::ossified_brute_flesh(
            color_override(spec, "pale_flesh", LinearRgb::new(0.56, 0.55, 0.52)),
            color_override(spec, "necrosis_crevice", LinearRgb::new(0.09, 0.05, 0.05)),
            color_override(spec, "bleached_bone", LinearRgb::new(0.78, 0.75, 0.68)),
            color_override(spec, "venous_blood", LinearRgb::new(0.44, 0.09, 0.08)),
        ),
        _ => {
            let base = color_override(spec, "base_color", LinearRgb::new(0.55, 0.55, 0.55));
            let roughness = spec.params.get("roughness").copied().unwrap_or(0.5);
            let metallic = spec.params.get("metallic").copied().unwrap_or(0.0);
            MaterialStack::new(&spec.preset_name).with_layer(MaterialLayer::new(
                "Base",
                LayerSurface::solid(base, roughness, metallic),
                SmartMask::Full,
            ))
        }
    };

    if let Some(&bump) = spec.params.get("bump_strength") {
        stack = stack.with_bump_strength(bump);
    }
    if let Some(&patina) = spec.params.get("patina_strength") {
        stack = stack.with_patina_strength(patina);
    }
    stack
}

fn resolve_skeleton_template(spec: &RigStageSpec) -> Result<SkeletonTemplate, String> {
    match spec.template_name.as_str() {
        "quadruped" => Ok(SkeletonTemplate::quadruped(spec.scale)),
        "winged_dragon" => Ok(SkeletonTemplate::winged_dragon(spec.scale)),
        "serpentine" => Ok(SkeletonTemplate::serpentine(8, 2.4 * spec.scale.max(0.1))),
        "asymmetric_mech" => Ok(SkeletonTemplate::asymmetric_mech(spec.scale)),
        other => Err(format!(
            "unknown rig template '{other}' (expected quadruped, winged_dragon, serpentine, or asymmetric_mech)"
        )),
    }
}

/// Converts a compiled [`Character`] (base mesh + attachments + skin weights +
/// corrective shapes) into a [`SkinnedMeshInput`] for [`SkinnedLodChain`].
fn character_to_skinned_mesh_input(character: &Character) -> SkinnedMeshInput {
    let mut bone_index: HashMap<BoneId, u16> = HashMap::new();
    for (idx, (bone_id, _)) in character.rig.bones().enumerate() {
        bone_index.insert(bone_id, idx as u16);
    }

    let mut point_index: HashMap<PointId, u32> = HashMap::new();
    let mut positions = Vec::new();
    let mut skin = Vec::new();

    for (point_id, point) in character.mesh.points() {
        let idx = positions.len() as u32;
        point_index.insert(point_id, idx);
        positions.push(point.at);

        let mut joints = [0u16; 4];
        let mut weights = [0.0f32; 4];
        for (slot, &(bone_id, w)) in point.weights.shares().iter().take(4).enumerate() {
            joints[slot] = bone_index.get(&bone_id).copied().unwrap_or(0);
            weights[slot] = w;
        }
        skin.push(SkinInfluence { joints, weights });
    }

    let vert_count = positions.len();
    let mut normals = vec![Vec3::ZERO; vert_count];
    let mut uvs = vec![[0.0f32; 2]; vert_count];
    let mut uv_assigned = vec![false; vert_count];
    let mut indices = Vec::new();
    let mut triangle_materials = Vec::new();

    for (_, face) in character.mesh.faces() {
        if face.corners.len() < 3 {
            continue;
        }
        for corner in &face.corners {
            if let Some(&vidx) = point_index.get(&corner.point) {
                let u = vidx as usize;
                if !uv_assigned[u] {
                    uvs[u] = [corner.uv.x, corner.uv.y];
                    uv_assigned[u] = true;
                }
            }
        }
        let Some(&i0) = point_index.get(&face.corners[0].point) else {
            continue;
        };
        for tri in face.corners[1..].windows(2) {
            let (Some(&i1), Some(&i2)) = (
                point_index.get(&tri[0].point),
                point_index.get(&tri[1].point),
            ) else {
                continue;
            };
            if i0 == i1 || i1 == i2 || i2 == i0 {
                continue;
            }
            let p0 = positions[i0 as usize];
            let p1 = positions[i1 as usize];
            let p2 = positions[i2 as usize];
            let face_n = (p1 - p0).cross(p2 - p0);
            normals[i0 as usize] += face_n;
            normals[i1 as usize] += face_n;
            normals[i2 as usize] += face_n;
            indices.extend_from_slice(&[i0, i1, i2]);
            triangle_materials.push(face.material as u32);
        }
    }

    for n in &mut normals {
        *n = n.normalize_or(Vec3::Y);
    }

    let morph_targets = character
        .mesh
        .shapes
        .iter()
        .map(|shape| {
            let mut position_deltas = vec![Vec3::ZERO; vert_count];
            for (&pid, &delta) in &shape.moves {
                if let Some(&vidx) = point_index.get(&pid) {
                    position_deltas[vidx as usize] = delta;
                }
            }
            MorphTargetDelta {
                name: shape.name.clone(),
                position_deltas,
                normal_deltas: vec![Vec3::ZERO; vert_count],
            }
        })
        .collect();

    SkinnedMeshInput {
        positions,
        normals,
        uvs,
        indices,
        skin,
        triangle_materials,
        morph_targets,
    }
}

/// Deterministic incremental asset compiler operating over [`AssetRecipe`] and
/// [`PipelineCache`].
#[derive(Clone, Copy, Debug, Default)]
pub struct AssetPipeline;

impl AssetPipeline {
    /// Compiles `recipe` through all 7 stages in topological order
    /// ([`StageKind::ALL_ORDERED`]), serving unchanged stages from `cache` and
    /// executing invalidated stages through `executor`.
    pub fn compile(
        recipe: &AssetRecipe,
        cache: &mut PipelineCache,
        executor: &dyn PipelineStageExecutor,
    ) -> Result<CompiledAsset, String> {
        let hashes = recipe.stage_hashes();
        let mut records = Vec::with_capacity(StageKind::ALL_ORDERED.len());

        // Stage 1: SourceGeometry
        let source_hash = hashes[&StageKind::SourceGeometry];
        let high_poly = if let Some(StagePayload::SourceGeometry(mesh)) =
            cache.get(StageKind::SourceGeometry, source_hash)
        {
            records.push(StageRunRecord {
                stage: StageKind::SourceGeometry,
                hash: source_hash,
                cached: true,
                duration_ms: 0.0,
            });
            mesh.clone()
        } else {
            let start = Instant::now();
            let mesh = executor.run_source_geometry(&recipe.source)?;
            let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
            cache.insert(
                StageKind::SourceGeometry,
                source_hash,
                StagePayload::SourceGeometry(mesh.clone()),
            );
            records.push(StageRunRecord {
                stage: StageKind::SourceGeometry,
                hash: source_hash,
                cached: false,
                duration_ms,
            });
            mesh
        };

        // Stage 2: RetopoAndUv
        let retopo_hash = hashes[&StageKind::RetopoAndUv];
        let low_poly = if let Some(StagePayload::RetopoAndUv(mesh)) =
            cache.get(StageKind::RetopoAndUv, retopo_hash)
        {
            records.push(StageRunRecord {
                stage: StageKind::RetopoAndUv,
                hash: retopo_hash,
                cached: true,
                duration_ms: 0.0,
            });
            mesh.clone()
        } else {
            let start = Instant::now();
            let mesh = executor.run_retopo_uv(&high_poly, &recipe.retopo)?;
            let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
            cache.insert(
                StageKind::RetopoAndUv,
                retopo_hash,
                StagePayload::RetopoAndUv(mesh.clone()),
            );
            records.push(StageRunRecord {
                stage: StageKind::RetopoAndUv,
                hash: retopo_hash,
                cached: false,
                duration_ms,
            });
            mesh
        };

        // Stage 3: HighToLowBake
        let bake_hash = hashes[&StageKind::HighToLowBake];
        let bake_result = if let Some(StagePayload::HighToLowBake(result)) =
            cache.get(StageKind::HighToLowBake, bake_hash)
        {
            records.push(StageRunRecord {
                stage: StageKind::HighToLowBake,
                hash: bake_hash,
                cached: true,
                duration_ms: 0.0,
            });
            result.clone()
        } else {
            let start = Instant::now();
            let result = executor
                .run_high_to_low_bake_result(&high_poly, &low_poly, &recipe.bake)?
                .map(Box::new);
            let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
            cache.insert(
                StageKind::HighToLowBake,
                bake_hash,
                StagePayload::HighToLowBake(result.clone()),
            );
            records.push(StageRunRecord {
                stage: StageKind::HighToLowBake,
                hash: bake_hash,
                cached: false,
                duration_ms,
            });
            result
        };
        let geometry_masks = bake_result.as_ref().map(|result| result.masks.clone());
        let detail_maps = recipe
            .bake
            .export_detail_maps
            .then(|| bake_result.as_ref().and_then(|result| result.maps.clone()))
            .flatten();

        // Stage 4: MaterialCook
        let material_hash = hashes[&StageKind::MaterialCook];
        let baked_pbr = if let Some(StagePayload::MaterialCook(pbr)) =
            cache.get(StageKind::MaterialCook, material_hash)
        {
            records.push(StageRunRecord {
                stage: StageKind::MaterialCook,
                hash: material_hash,
                cached: true,
                duration_ms: 0.0,
            });
            pbr.clone()
        } else {
            let start = Instant::now();
            let pbr = executor.run_material_cook_recipe(
                geometry_masks.as_ref(),
                recipe,
                bake_result.as_deref(),
            )?;
            let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
            cache.insert(
                StageKind::MaterialCook,
                material_hash,
                StagePayload::MaterialCook(pbr.clone()),
            );
            records.push(StageRunRecord {
                stage: StageKind::MaterialCook,
                hash: material_hash,
                cached: false,
                duration_ms,
            });
            pbr
        };

        // Stage 5: RigAndCorrectives
        let rig_hash = hashes[&StageKind::RigAndCorrectives];
        let rig = if let Some(StagePayload::RigAndCorrectives(rig_out)) =
            cache.get(StageKind::RigAndCorrectives, rig_hash)
        {
            records.push(StageRunRecord {
                stage: StageKind::RigAndCorrectives,
                hash: rig_hash,
                cached: true,
                duration_ms: 0.0,
            });
            rig_out.as_deref().cloned()
        } else {
            let start = Instant::now();
            let rig_out = executor.run_rig_and_correctives(&low_poly, &recipe.rig)?;
            let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
            cache.insert(
                StageKind::RigAndCorrectives,
                rig_hash,
                StagePayload::RigAndCorrectives(rig_out.clone().map(Box::new)),
            );
            records.push(StageRunRecord {
                stage: StageKind::RigAndCorrectives,
                hash: rig_hash,
                cached: false,
                duration_ms,
            });
            rig_out
        };

        // Stage 6: SkinAwareLods
        let lods_hash = hashes[&StageKind::SkinAwareLods];
        let lod_chain = if let Some(StagePayload::SkinAwareLods(chain)) =
            cache.get(StageKind::SkinAwareLods, lods_hash)
        {
            records.push(StageRunRecord {
                stage: StageKind::SkinAwareLods,
                hash: lods_hash,
                cached: true,
                duration_ms: 0.0,
            });
            chain.clone()
        } else {
            let start = Instant::now();
            let chain = executor.run_skin_aware_lods(&low_poly, rig.as_ref(), &recipe.lods)?;
            let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
            cache.insert(
                StageKind::SkinAwareLods,
                lods_hash,
                StagePayload::SkinAwareLods(chain.clone()),
            );
            records.push(StageRunRecord {
                stage: StageKind::SkinAwareLods,
                hash: lods_hash,
                cached: false,
                duration_ms,
            });
            chain
        };

        // Stage 7: GlbPackage
        let glb_hash = hashes[&StageKind::GlbPackage];
        let glb_bytes = if let Some(StagePayload::GlbPackage(bytes)) =
            cache.get(StageKind::GlbPackage, glb_hash)
        {
            records.push(StageRunRecord {
                stage: StageKind::GlbPackage,
                hash: glb_hash,
                cached: true,
                duration_ms: 0.0,
            });
            bytes.clone()
        } else {
            let start = Instant::now();
            let mut bytes = executor.run_glb_package_with_maps(
                &recipe.name,
                &lod_chain,
                baked_pbr.as_ref(),
                rig.as_ref(),
                sculpt_normal_maps(recipe, bake_result.as_deref()),
            )?;
            if recipe.bake.export_detail_maps {
                if let (Some(glb), Some(maps)) = (bytes.as_ref(), detail_maps.as_ref()) {
                    bytes = Some(crate::detail_maps::embed_bake_detail_maps(
                        glb,
                        maps,
                        recipe.bake.displacement_range,
                        recipe.bake.parallax_scale,
                    )?);
                }
            }
            let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
            cache.insert(
                StageKind::GlbPackage,
                glb_hash,
                StagePayload::GlbPackage(bytes.clone()),
            );
            records.push(StageRunRecord {
                stage: StageKind::GlbPackage,
                hash: glb_hash,
                cached: false,
                duration_ms,
            });
            bytes
        };

        let lod_triangle_counts = lod_chain
            .levels()
            .iter()
            .map(|lvl| lvl.mesh.triangle_count())
            .collect();

        let report = CompileReport {
            recipe_name: recipe.name.clone(),
            stages: records,
            high_poly_triangles: high_poly.triangle_count(),
            low_poly_triangles: low_poly.triangle_count(),
            lod_triangle_counts,
        };

        Ok(CompiledAsset {
            name: recipe.name.clone(),
            high_poly,
            low_poly,
            geometry_masks,
            detail_maps,
            baked_pbr,
            rig,
            lod_chain,
            glb_bytes,
            report,
        })
    }
}

// =============================================================================
// Internal Geometry Helpers
// =============================================================================

fn evaluate_source_geometry(source: &GeometrySource) -> Result<MeshArtifact, String> {
    match source {
        GeometrySource::Sdf {
            field,
            voxel_size,
            narrow_band_voxels,
            smooth_iterations,
        } => {
            if field.nodes.is_empty() {
                return Err("SDF source field contains no primitives".to_string());
            }
            let mut grid =
                SparseSdfGrid::sample_from_field(field, *voxel_size, *narrow_band_voxels);
            if *smooth_iterations > 0 {
                grid.smooth_narrow_band(*smooth_iterations, 0.5);
            }
            let normal_field = (*smooth_iterations == 0).then_some(field);
            let extracted = extract_surface_mesh(&grid, normal_field);
            if extracted.triangle_count() == 0 {
                return Err("SDF surface extraction produced zero triangles".to_string());
            }
            Ok(MeshArtifact::from_extracted_mesh(&extracted, Some(field)))
        }
        GeometrySource::PolyStack {
            stack,
            auto_smooth_deg,
        } => {
            let evaluated = stack.evaluate()?;
            let render_mesh = evaluated.to_render_triangles(*auto_smooth_deg);
            if render_mesh.indices.len() < 3 {
                return Err("modifier stack produced zero triangles".to_string());
            }
            Ok(MeshArtifact::from_render_tri_mesh(render_mesh))
        }
        GeometrySource::Kitbash {
            assembly,
            auto_smooth_deg,
        } => {
            let flattened = assembly.flatten_to_mesh()?;
            let render_mesh = flattened.to_render_triangles(*auto_smooth_deg);
            if render_mesh.indices.len() < 3 {
                return Err("kitbash assembly produced zero triangles".to_string());
            }
            Ok(MeshArtifact::from_render_tri_mesh(render_mesh))
        }
        GeometrySource::Multires {
            base_mesh,
            subdivision_levels,
            stamps,
            strokes,
        } => {
            let sculpt_mesh = base_mesh.to_sculpt_mesh();
            let (raw_positions, _, _, raw_indices) = sculpt_mesh.to_triangles();
            let base_positions: Vec<Vec3> =
                raw_positions.into_iter().map(Vec3::from_array).collect();
            let base_faces: Vec<[u32; 3]> = raw_indices.as_chunks::<3>().0.to_vec();
            if base_positions.is_empty() || base_faces.is_empty() {
                return Err("multires base mesh contains zero triangles".to_string());
            }

            let mut sculpt = MultiresSculpt::from_triangles(base_positions, base_faces);
            for _ in 0..*subdivision_levels {
                if sculpt
                    .try_add_subdivision_level(DEFAULT_SCULPT_VERTEX_BUDGET)
                    .is_none()
                {
                    return Err(format!(
                        "multires subdivision exceeded the {} vertex budget",
                        DEFAULT_SCULPT_VERTEX_BUDGET
                    ));
                }
            }

            let max_level = sculpt.max_level();
            for stamp in stamps {
                let target_level = stamp.level.min(max_level);
                match stamp.alpha {
                    MultiresAlphaKind::SoftDome => {
                        sculpt.apply_alpha_stamp(
                            target_level,
                            stamp.center,
                            stamp.extent,
                            stamp.strength,
                            &MultiresAlpha::SmoothDome,
                        );
                    }
                    MultiresAlphaKind::Scales => {
                        sculpt.apply_alpha_stamp(
                            target_level,
                            stamp.center,
                            stamp.extent,
                            stamp.strength,
                            &MultiresAlpha::Scales { frequency: 3.0 },
                        );
                    }
                    MultiresAlphaKind::CreaseLine => {
                        sculpt.apply_alpha_stamp(
                            target_level,
                            stamp.center,
                            stamp.extent,
                            stamp.strength,
                            &MultiresAlpha::SharpCrease,
                        );
                    }
                    MultiresAlphaKind::RivetRing => {
                        sculpt.apply_detail_stamp(
                            target_level,
                            stamp.center,
                            stamp.extent,
                            stamp.strength,
                            sample_rivet_ring_alpha,
                        );
                    }
                }
            }

            apply_strokes(&mut sculpt, strokes)?;

            let extracted = sculpt.active_mesh(max_level);
            if extracted.triangle_count() == 0 {
                return Err("multires sculpt produced zero triangles".to_string());
            }
            Ok(MeshArtifact::from_extracted_mesh(&extracted, None))
        }
        GeometrySource::SculptSurface {
            field,
            voxel_size,
            narrow_band_voxels,
            subdivision_levels,
            project_to_sdf,
            crease_angle_deg,
            max_vertices,
            micro_amplitude,
            micro_frequency,
            micro_octaves,
            micro_seed,
            chain_runs,
        } => {
            let mut extracted = build_sculpt_surface(&SculptSurfaceSpec {
                field: field.clone(),
                voxel_size: *voxel_size,
                narrow_band_voxels: *narrow_band_voxels,
                subdivision_levels: *subdivision_levels,
                project_to_sdf: *project_to_sdf,
                crease_angle_deg: *crease_angle_deg,
                max_vertices: *max_vertices,
                micro_amplitude: *micro_amplitude,
                micro_frequency: *micro_frequency,
                micro_octaves: *micro_octaves,
                micro_seed: *micro_seed,
                chain_runs: chain_runs.clone(),
            })?;
            let body_tris = extracted.triangle_count();
            let mut chain_slots = Vec::new();
            for run in chain_runs {
                let chain = crate::sculpt_surface::build_chain_run(
                    &run.points,
                    run.link_major,
                    run.link_minor,
                    run.wire,
                );
                chain_slots.extend(std::iter::repeat_n(run.material_id, chain.triangle_count()));
                crate::sculpt_surface::merge_extracted_meshes(&mut extracted, &chain);
            }
            let mut artifact = MeshArtifact::from_extracted_mesh(&extracted, Some(field));
            for (offset, slot) in chain_slots.into_iter().enumerate() {
                if let Some(material) = artifact.triangle_materials.get_mut(body_tris + offset) {
                    *material = slot;
                }
            }
            Ok(artifact)
        }
    }
}

/// Evaluates an embossed ring of 8 periodic rivets in normalized disk coordinates `(u, v)`.
fn sample_rivet_ring_alpha(u: f32, v: f32) -> f32 {
    let r2 = u * u + v * v;
    if r2 >= 1.0 {
        return 0.0;
    }
    let r = r2.sqrt();
    let ring = (-((r - 0.65) / 0.18).powi(2)).exp();
    let theta = v.atan2(u);
    let rivet = (0.5 + 0.5 * (theta * 8.0).cos()).powi(2);
    let falloff = (1.0 - r2) * (1.0 - r2);
    falloff * ring * (0.35 + 0.65 * rivet)
}

/// Spherical equirectangular UV projection around the origin.
fn spherical_uv(offset: Vec3) -> [f32; 2] {
    let dir = offset.normalize_or(Vec3::Y);
    let u = dir.z.atan2(dir.x) / TAU + 0.5;
    let v = 0.5 - dir.y.clamp(-1.0, 1.0).asin() / PI;
    [u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)]
}

/// Encodes a row-major RGBA8 pixel buffer into an in-memory PNG image.
pub(crate) fn encode_rgba8_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("PNG dimensions must be non-zero".to_string());
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "PNG buffer dimensions overflowed".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA8 buffer length {} does not match {}x{}x4 ({expected})",
            rgba.len(),
            width,
            height
        ));
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.set_filter(png::Filter::Sub);
    let mut writer = encoder
        .write_header()
        .map_err(|err| format!("failed to write PNG header: {err}"))?;
    writer
        .write_image_data(rgba)
        .map_err(|err| format!("failed to write PNG image data: {err}"))?;
    drop(writer);
    Ok(out)
}

/// PNG-encoded PBR texture payloads derived from [`BakedPbrMaps`].
struct EncodedPbrPngs {
    albedo_png: Vec<u8>,
    surface_png: Vec<u8>,
    normal_png: Option<Vec<u8>>,
}

fn encode_pbr_pngs(pbr: &BakedPbrMaps) -> Result<EncodedPbrPngs, String> {
    encode_pbr_pngs_with_sculpt_normals(pbr, None)
}

fn encode_pbr_pngs_with_sculpt_normals(
    pbr: &BakedPbrMaps,
    bake_maps: Option<&BakedMeshMaps>,
) -> Result<EncodedPbrPngs, String> {
    let albedo_png = encode_rgba8_png(pbr.width, pbr.height, &pbr.albedo_rgba8)?;
    let surface_png = encode_rgba8_png(pbr.width, pbr.height, &pbr.metallic_roughness_rgba8)?;
    let material_normals = pbr.bake_normal_map();
    let normal_rgba = match bake_maps {
        Some(maps)
            if maps.width == pbr.width
                && maps.height == pbr.height
                && maps.tangent_normal.len() == (pbr.width as usize) * (pbr.height as usize) =>
        {
            blend_sculpt_and_material_normals(&maps.tangent_normal_rgba8(), &material_normals)
        }
        _ => material_normals,
    };
    let normal_png = if !normal_rgba.is_empty() {
        Some(encode_rgba8_png(pbr.width, pbr.height, &normal_rgba)?)
    } else {
        None
    };
    Ok(EncodedPbrPngs {
        albedo_png,
        surface_png,
        normal_png,
    })
}

fn blend_sculpt_and_material_normals(sculpt: &[u8], material: &[u8]) -> Vec<u8> {
    if sculpt.len() != material.len() || sculpt.is_empty() {
        return if sculpt.is_empty() {
            material.to_vec()
        } else {
            sculpt.to_vec()
        };
    }
    let mut out = vec![0_u8; sculpt.len()];
    for i in (0..sculpt.len()).step_by(4) {
        let sn = Vec3::new(
            sculpt[i] as f32 / 127.5 - 1.0,
            sculpt[i + 1] as f32 / 127.5 - 1.0,
            sculpt[i + 2] as f32 / 127.5 - 1.0,
        );
        let mn = Vec3::new(
            material[i] as f32 / 127.5 - 1.0,
            material[i + 1] as f32 / 127.5 - 1.0,
            material[i + 2] as f32 / 127.5 - 1.0,
        );
        let blended = Vec3::new(sn.x + mn.x, sn.y + mn.y, sn.z.max(0.15) * mn.z.max(0.15))
            .normalize_or(Vec3::Z);
        out[i] = ((blended.x * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        out[i + 1] = ((blended.y * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        out[i + 2] = ((blended.z * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        out[i + 3] = 255;
    }
    out
}

fn sculpt_normal_maps<'a>(
    recipe: &AssetRecipe,
    bake: Option<&'a BakeStageResult>,
) -> Option<&'a BakedMeshMaps> {
    let wants = matches!(recipe.source, GeometrySource::SculptSurface { .. })
        || !recipe.material_slots.is_empty();
    wants
        .then_some(())
        .and(bake)
        .and_then(|result| result.maps.as_deref())
}

fn apply_cavity_ao_overlay(albedo: &mut [u8], maps: &BakedMeshMaps) {
    let total = maps.ambient_occlusion.len().min(maps.curvature.len());
    for i in 0..total {
        let px = i * 4;
        if px + 2 >= albedo.len() {
            break;
        }
        let ao = maps.ambient_occlusion[i].clamp(0.0, 1.0);
        let cavity = ((0.5 - maps.curvature[i]) * 2.0).clamp(0.0, 1.0);
        let shade = (0.58 + 0.42 * ao) * (1.0 - 0.28 * cavity);
        for channel in 0..3 {
            albedo[px + channel] = ((albedo[px + channel] as f32) * shade)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }
}

fn cook_material_slots(
    masks: Option<&GeometryMasks>,
    fallback: &MaterialStageSpec,
    slots: &[MaterialSlotSpec],
    bake: Option<&BakeStageResult>,
) -> Result<Option<BakedPbrMaps>, String> {
    let (width, height, owned_fallback) = match masks {
        Some(m) => (m.width.max(1), m.height.max(1), None),
        None => {
            let w = fallback
                .params
                .get("texture_width")
                .copied()
                .unwrap_or(64.0)
                .clamp(4.0, 2048.0) as u32;
            let h = fallback
                .params
                .get("texture_height")
                .copied()
                .unwrap_or(64.0)
                .clamp(4.0, 2048.0) as u32;
            (w, h, Some(GeometryMasks::flat(w, h)))
        }
    };
    let effective_masks = masks
        .or(owned_fallback.as_ref())
        .ok_or_else(|| "missing geometry masks for material cook".to_string())?;

    let mut cooked = Vec::with_capacity(slots.len());
    for slot in slots {
        cooked.push((slot.slot, slot.stack.bake(width, height, effective_masks)?));
    }
    if cooked.is_empty() {
        return Ok(None);
    }

    let total = (width as usize) * (height as usize);
    let mut albedo = cooked[0].1.albedo_rgba8.clone();
    let mut mr = cooked[0].1.metallic_roughness_rgba8.clone();
    let mut height_field = cooked[0].1.height_field.clone();
    let material_ids = bake
        .and_then(|result| result.maps.as_deref())
        .map(|maps| maps.material_id.as_slice());

    if let Some(ids) = material_ids {
        for i in 0..total.min(ids.len()) {
            let slot_id = ids[i];
            if let Some((_, maps)) = cooked.iter().find(|(slot, _)| *slot == slot_id) {
                let px = i * 4;
                if px + 3 < maps.albedo_rgba8.len() && px + 3 < albedo.len() {
                    albedo[px..px + 4].copy_from_slice(&maps.albedo_rgba8[px..px + 4]);
                }
                if px + 3 < maps.metallic_roughness_rgba8.len() && px + 3 < mr.len() {
                    mr[px..px + 4].copy_from_slice(&maps.metallic_roughness_rgba8[px..px + 4]);
                }
                if i < maps.height_field.len() && i < height_field.len() {
                    height_field[i] = maps.height_field[i];
                }
            }
        }
    }

    if let Some(result) = bake.and_then(|result| result.maps.as_deref()) {
        apply_cavity_ao_overlay(&mut albedo, result);
    }

    Ok(Some(BakedPbrMaps {
        width,
        height,
        albedo_rgba8: albedo,
        metallic_roughness_rgba8: mr,
        height_field,
        normal_strength: cooked[0].1.normal_strength,
    }))
}

/// Canonicalizes non-finite or `-0.0` floats for glTF accessor bounds and binary buffers.
#[inline]
fn canon_f32(v: f32) -> f32 {
    if !v.is_finite() || v == 0.0 {
        0.0
    } else {
        v
    }
}

/// Packages an unrigged mesh and cooked [`BakedPbrMaps`] into a 4-byte-aligned
/// binary glTF 2.0 (`.glb`) buffer with Forsyth vertex-cache optimized indices,
/// explicit `TANGENT` (`VEC4`) attributes, embedded PNG `baseColorTexture`,
/// `metallicRoughnessTexture`, optional `normalTexture`, optional advanced PBR
/// extensions (`KHR_materials_clearcoat`, `KHR_materials_sheen`,
/// `KHR_materials_anisotropy`, `extras.rndr_subsurface`), and zero fake bones.
fn package_unrigged_textured_glb(
    recipe_name: &str,
    mesh: &SkinnedSimplifiedMesh,
    pbr: &BakedPbrMaps,
    extensions: PbrExtensions,
) -> Result<Vec<u8>, String> {
    package_unrigged_textured_glb_with_sculpt_normals(recipe_name, mesh, pbr, extensions, None)
}

fn package_unrigged_textured_glb_with_sculpt_normals(
    recipe_name: &str,
    mesh: &SkinnedSimplifiedMesh,
    pbr: &BakedPbrMaps,
    extensions: PbrExtensions,
    bake_maps: Option<&BakedMeshMaps>,
) -> Result<Vec<u8>, String> {
    let encoded = encode_pbr_pngs_with_sculpt_normals(pbr, bake_maps)?;
    package_unrigged_lod_glb(recipe_name, mesh, Some(&encoded), extensions)
}

/// Packages an unrigged LOD mesh with optional pre-encoded PBR PNG textures and
/// [`PbrExtensions`] into a 4-byte-aligned binary glTF 2.0 (`.glb`) payload using
/// Forsyth-optimized indices and explicit MikkTSpace-compatible `TANGENT` (`VEC4`).
fn package_unrigged_lod_glb(
    recipe_name: &str,
    mesh: &SkinnedSimplifiedMesh,
    encoded_pbr: Option<&EncodedPbrPngs>,
    extensions: PbrExtensions,
) -> Result<Vec<u8>, String> {
    const TARGET_ARRAY_BUFFER: u32 = 34962;
    const TARGET_ELEMENT_ARRAY_BUFFER: u32 = 34963;
    const COMPONENT_UNSIGNED_INT: u32 = 5125;
    const COMPONENT_FLOAT: u32 = 5126;
    const MODE_TRIANGLES: u32 = 4;

    let vert_count = mesh.positions.len();
    let index_count = (mesh.indices.len() / 3) * 3;
    if vert_count == 0 || index_count < 3 {
        return Ok(Vec::new());
    }

    let optimized_indices = optimize_vertex_cache(&mesh.indices[..index_count], vert_count);
    let tangents = compute_vertex_tangents(
        &mesh.positions,
        &mesh.normals,
        &mesh.uvs,
        &optimized_indices,
    );

    let mut bin: Vec<u8> = Vec::new();
    let mut views: Vec<Value> = Vec::new();
    let mut push_view = |bytes: &[u8], target: Option<u32>| -> usize {
        let offset = bin.len();
        bin.extend_from_slice(bytes);
        bin.resize(bin.len().next_multiple_of(4), 0);
        let mut view = json!({
            "buffer": 0,
            "byteOffset": offset,
            "byteLength": bytes.len(),
        });
        if let Some(t) = target {
            view["target"] = json!(t);
        }
        views.push(view);
        views.len() - 1
    };

    // Pack POSITION and compute bounds.
    let mut min_p = [f32::INFINITY; 3];
    let mut max_p = [f32::NEG_INFINITY; 3];
    let mut pos_bytes = Vec::with_capacity(vert_count * 12);
    for p in &mesh.positions {
        let arr = p.to_array();
        for (axis, &raw) in arr.iter().enumerate() {
            let v = canon_f32(raw);
            if v < min_p[axis] {
                min_p[axis] = v;
            }
            if v > max_p[axis] {
                max_p[axis] = v;
            }
            pos_bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    let min_clean = [
        canon_f32(min_p[0]),
        canon_f32(min_p[1]),
        canon_f32(min_p[2]),
    ];
    let max_clean = [
        canon_f32(max_p[0]),
        canon_f32(max_p[1]),
        canon_f32(max_p[2]),
    ];
    let pos_view = push_view(&pos_bytes, Some(TARGET_ARRAY_BUFFER));

    // Pack NORMAL.
    let mut norm_bytes = Vec::with_capacity(vert_count * 12);
    for i in 0..vert_count {
        let n = mesh.normals.get(i).copied().unwrap_or(Vec3::Y).to_array();
        for c in n {
            norm_bytes.extend_from_slice(&canon_f32(c).to_le_bytes());
        }
    }
    let norm_view = push_view(&norm_bytes, Some(TARGET_ARRAY_BUFFER));

    // Pack TEXCOORD_0.
    let mut uv_bytes = Vec::with_capacity(vert_count * 8);
    for i in 0..vert_count {
        let uv = mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
        for c in uv {
            uv_bytes.extend_from_slice(&canon_f32(c).to_le_bytes());
        }
    }
    let uv_view = push_view(&uv_bytes, Some(TARGET_ARRAY_BUFFER));

    // Pack TANGENT (VEC4: unit xyz + handedness w in {-1.0, +1.0}).
    let mut tan_bytes = Vec::with_capacity(vert_count * 16);
    for t in &tangents {
        for c in t {
            tan_bytes.extend_from_slice(&canon_f32(*c).to_le_bytes());
        }
    }
    let tan_view = push_view(&tan_bytes, Some(TARGET_ARRAY_BUFFER));

    // Pack Forsyth-optimized INDICES.
    let mut idx_bytes = Vec::with_capacity(optimized_indices.len() * 4);
    for &idx in &optimized_indices {
        idx_bytes.extend_from_slice(&idx.to_le_bytes());
    }
    let idx_view = push_view(&idx_bytes, Some(TARGET_ELEMENT_ARRAY_BUFFER));

    let mut images: Vec<Value> = Vec::new();
    let mut textures: Vec<Value> = Vec::new();

    let mut material = Map::new();
    material.insert("name".into(), json!(recipe_name));
    if let Some(encoded) = encoded_pbr {
        // Pack PNG images into bufferViews (no `target` per glTF 2.0 spec).
        let albedo_view = push_view(&encoded.albedo_png, None);
        let surface_view = push_view(&encoded.surface_png, None);
        images.push(json!({ "bufferView": albedo_view, "mimeType": "image/png" }));
        images.push(json!({ "bufferView": surface_view, "mimeType": "image/png" }));
        textures.push(json!({ "source": 0, "sampler": 0 }));
        textures.push(json!({ "source": 1, "sampler": 0 }));

        material.insert(
            "pbrMetallicRoughness".into(),
            json!({
                "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                "baseColorTexture": { "index": 0 },
                "metallicFactor": 1.0,
                "roughnessFactor": 1.0,
                "metallicRoughnessTexture": { "index": 1 },
            }),
        );
        if let Some(normal_png) = &encoded.normal_png {
            let normal_view = push_view(normal_png, None);
            let normal_idx = images.len();
            images.push(json!({ "bufferView": normal_view, "mimeType": "image/png" }));
            textures.push(json!({ "source": normal_idx, "sampler": 0 }));
            material.insert("normalTexture".into(), json!({ "index": normal_idx }));
        }
    } else {
        material.insert(
            "pbrMetallicRoughness".into(),
            json!({
                "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                "metallicFactor": 0.0,
                "roughnessFactor": 0.5,
            }),
        );
    }

    let mut extensions_used: BTreeSet<&'static str> = BTreeSet::new();
    if !extensions.is_default() {
        let mut mat_exts = Map::new();
        if extensions.has_clearcoat() {
            extensions_used.insert("KHR_materials_clearcoat");
            mat_exts.insert(
                "KHR_materials_clearcoat".into(),
                json!({
                    "clearcoatFactor": canon_f32(extensions.clearcoat_factor).clamp(0.0, 1.0),
                    "clearcoatRoughnessFactor": canon_f32(extensions.clearcoat_roughness).clamp(0.0, 1.0),
                }),
            );
        }
        if extensions.has_sheen() {
            extensions_used.insert("KHR_materials_sheen");
            mat_exts.insert(
                "KHR_materials_sheen".into(),
                json!({
                    "sheenColorFactor": [
                        canon_f32(extensions.sheen_color[0]).clamp(0.0, 1.0),
                        canon_f32(extensions.sheen_color[1]).clamp(0.0, 1.0),
                        canon_f32(extensions.sheen_color[2]).clamp(0.0, 1.0),
                    ],
                    "sheenRoughnessFactor": canon_f32(extensions.sheen_roughness).clamp(0.0, 1.0),
                }),
            );
        }
        if extensions.has_anisotropy() {
            extensions_used.insert("KHR_materials_anisotropy");
            mat_exts.insert(
                "KHR_materials_anisotropy".into(),
                json!({
                    "anisotropyStrength": canon_f32(extensions.anisotropy_strength).clamp(0.0, 1.0),
                    "anisotropyRotation": canon_f32(extensions.anisotropy_rotation),
                }),
            );
        }
        if !mat_exts.is_empty() {
            material.insert("extensions".into(), Value::Object(mat_exts));
        }
        if extensions.has_subsurface() {
            material.insert(
                "extras".into(),
                json!({
                    "rndr_subsurface": {
                        "strength": canon_f32(extensions.subsurface_strength).clamp(0.0, 1.0),
                        "color": [
                            canon_f32(extensions.subsurface_color[0]).clamp(0.0, 1.0),
                            canon_f32(extensions.subsurface_color[1]).clamp(0.0, 1.0),
                            canon_f32(extensions.subsurface_color[2]).clamp(0.0, 1.0),
                        ],
                        "extent": canon_f32(extensions.subsurface_extent).max(0.0),
                    }
                }),
            );
        }
    }

    let mut doc = Map::new();
    doc.insert(
        "asset".into(),
        json!({
            "version": "2.0",
            "generator": "rndr_pipeline",
        }),
    );
    if !extensions_used.is_empty() {
        let used: Vec<&str> = extensions_used.into_iter().collect();
        doc.insert("extensionsUsed".into(), json!(used));
    }
    doc.insert("scene".into(), json!(0));
    doc.insert(
        "scenes".into(),
        json!([{
            "name": recipe_name,
            "nodes": [0],
        }]),
    );
    doc.insert(
        "nodes".into(),
        json!([{
            "name": recipe_name,
            "mesh": 0,
        }]),
    );
    doc.insert(
        "meshes".into(),
        json!([{
            "name": recipe_name,
            "primitives": [{
                "attributes": {
                    "POSITION": 0,
                    "NORMAL": 1,
                    "TEXCOORD_0": 2,
                    "TANGENT": 3,
                },
                "indices": 4,
                "material": 0,
                "mode": MODE_TRIANGLES,
            }],
        }]),
    );
    doc.insert("materials".into(), json!([Value::Object(material)]));
    if !images.is_empty() {
        doc.insert("textures".into(), json!(textures));
        doc.insert("images".into(), json!(images));
        doc.insert(
            "samplers".into(),
            json!([{
                "magFilter": 9729,
                "minFilter": 9987,
                "wrapS": 10497,
                "wrapT": 10497,
            }]),
        );
    }
    doc.insert(
        "accessors".into(),
        json!([
            {
                "bufferView": pos_view,
                "byteOffset": 0,
                "componentType": COMPONENT_FLOAT,
                "count": vert_count,
                "type": "VEC3",
                "min": min_clean,
                "max": max_clean,
            },
            {
                "bufferView": norm_view,
                "byteOffset": 0,
                "componentType": COMPONENT_FLOAT,
                "count": vert_count,
                "type": "VEC3",
            },
            {
                "bufferView": uv_view,
                "byteOffset": 0,
                "componentType": COMPONENT_FLOAT,
                "count": vert_count,
                "type": "VEC2",
            },
            {
                "bufferView": tan_view,
                "byteOffset": 0,
                "componentType": COMPONENT_FLOAT,
                "count": vert_count,
                "type": "VEC4",
            },
            {
                "bufferView": idx_view,
                "byteOffset": 0,
                "componentType": COMPONENT_UNSIGNED_INT,
                "count": optimized_indices.len(),
                "type": "SCALAR",
            },
        ]),
    );
    doc.insert("bufferViews".into(), json!(views));
    doc.insert(
        "buffers".into(),
        json!([{
            "byteLength": bin.len(),
        }]),
    );

    let mut json_bytes = serde_json::to_vec(&Value::Object(doc))
        .map_err(|err| format!("failed to serialize glTF JSON: {err}"))?;
    json_bytes.resize(json_bytes.len().next_multiple_of(4), b' ');

    let total_len = 12usize
        .checked_add(8 + json_bytes.len())
        .and_then(|n| n.checked_add(8 + bin.len()))
        .ok_or_else(|| "GLB payload size overflowed".to_string())?;
    let total_len_u32 =
        u32::try_from(total_len).map_err(|_| "GLB payload exceeds 4 GiB limit".to_string())?;

    let mut glb = Vec::with_capacity(total_len);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2_u32.to_le_bytes());
    glb.extend_from_slice(&total_len_u32.to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&bin);
    Ok(glb)
}

/// Packages a rigged, skin-aware LOD mesh into a binary glTF 2.0 (`.glb`) payload
/// reusing the base [`Character`] skeleton, materials, animations, Forsyth vertex-cache
/// optimization per material slot, embedded cooked PBR PNGs, and [`PbrExtensions`].
fn package_rigged_lod_glb(
    lod_name: &str,
    base_character: &Character,
    mesh: &SkinnedSimplifiedMesh,
    encoded_pbr: Option<&EncodedPbrPngs>,
    extensions: PbrExtensions,
) -> Result<Vec<u8>, String> {
    let vert_count = mesh.positions.len();
    let index_count = (mesh.indices.len() / 3) * 3;
    if vert_count == 0 || index_count < 3 {
        return Ok(Vec::new());
    }

    let bone_ids: Vec<BoneId> = base_character.rig.bones().map(|(id, _)| id).collect();
    if bone_ids.is_empty() {
        return package_unrigged_lod_glb(lod_name, mesh, encoded_pbr, extensions);
    }

    let mut lod_mesh = CharacterMesh::new();
    let mut point_ids: Vec<PointId> = Vec::with_capacity(vert_count);
    for (vi, &pos) in mesh.positions.iter().enumerate() {
        let weights = if let Some(inf) = mesh.skin.get(vi) {
            let mut shares = Vec::with_capacity(4);
            for slot in 0..4 {
                let w = inf.weights[slot];
                if w > 0.0 && w.is_finite() {
                    let bi = usize::from(inf.joints[slot]).min(bone_ids.len() - 1);
                    shares.push((bone_ids[bi], w));
                }
            }
            if shares.is_empty() {
                Weights::of(bone_ids[0])
            } else {
                Weights::new(shares)
            }
        } else {
            Weights::of(bone_ids[0])
        };
        point_ids.push(lod_mesh.add_point(pos, weights));
    }

    let mut materials = base_character.materials.clone();
    if materials.is_empty() {
        materials.push(Material::new(lod_name, Color::WHITE));
    }
    let mat_count = materials.len();

    let (tris, _) = mesh.indices[..index_count].as_chunks::<3>();
    let mut by_material: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for (ti, &tri) in tris.iter().enumerate() {
        let slot = mesh.triangle_materials.get(ti).copied().unwrap_or(0) as usize;
        let clamped_slot = slot.min(mat_count - 1);
        by_material
            .entry(clamped_slot)
            .or_default()
            .extend_from_slice(&tri);
    }

    for (slot, raw_indices) in by_material {
        let opt_indices = optimize_vertex_cache(&raw_indices, vert_count);
        for &[i0, i1, i2] in opt_indices.as_chunks::<3>().0 {
            let (a, b, c) = (i0 as usize, i1 as usize, i2 as usize);
            if a == b || b == c || c == a || a >= vert_count || b >= vert_count || c >= vert_count {
                continue;
            }
            let corners = [a, b, c]
                .map(|idx| {
                    let uv = mesh.uvs.get(idx).copied().unwrap_or([0.0, 0.0]);
                    let normal = mesh
                        .normals
                        .get(idx)
                        .copied()
                        .filter(|n| n.length_squared() > 1e-10);
                    CharacterCorner {
                        point: point_ids[idx],
                        uv: Vec2::new(uv[0], uv[1]),
                        normal,
                    }
                })
                .into();
            lod_mesh.add_face(corners, slot);
        }
    }

    for mt in &mesh.morph_targets {
        let mut moves = BTreeMap::new();
        for (vi, &delta) in mt.position_deltas.iter().enumerate() {
            if vi < point_ids.len() && delta.is_finite() && delta.length_squared() > 1e-12 {
                moves.insert(point_ids[vi], delta);
            }
        }
        lod_mesh.shapes.push(ShapeKey {
            name: mt.name.clone(),
            moves,
        });
    }

    if let Some(encoded) = encoded_pbr {
        let maps = Maps {
            color: Some(Picture::new(encoded.albedo_png.clone())?),
            bumps: encoded
                .normal_png
                .as_ref()
                .map(|bytes| Picture::new(bytes.clone()))
                .transpose()?,
            surface: Some(Picture::new(encoded.surface_png.clone())?),
            ..Maps::default()
        };
        let mat0 = &mut materials[0];
        mat0.color = Color::WHITE;
        mat0.metallic = 1.0;
        mat0.roughness = 1.0;
        mat0.maps = maps;
    }
    if !extensions.is_default() {
        materials[0].extensions = extensions;
    }

    let mut lod_char = Character::default();
    lod_char.mesh = lod_mesh;
    lod_char.rig = base_character.rig.clone();
    lod_char.materials = materials;
    lod_char.motions = base_character.motions.clone();
    lod_char.to_glb()
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::poly_edit::{AssemblyNode, KitbashPart};

    fn sample_sdf_recipe() -> AssetRecipe {
        let mut field = SdfField::new();
        field.push_with_material(
            SdfBoolOp::Union,
            SdfPrimitive::Sphere {
                center: Vec3::ZERO,
                extent: 0.75,
            },
            0,
        );
        field.push_with_material(
            SdfBoolOp::SmoothUnion { blend: 0.15 },
            SdfPrimitive::Capsule {
                start: Vec3::new(0.0, 0.45, 0.0),
                end: Vec3::new(0.0, 1.05, 0.0),
                thickness: 0.35,
            },
            1,
        );

        let mut recipe = AssetRecipe::new(
            "organic_creature",
            GeometrySource::Sdf {
                field,
                voxel_size: 0.14,
                narrow_band_voxels: 3.0,
                smooth_iterations: 1,
            },
        );
        recipe.retopo.target_triangles = 220;
        recipe.lods.ratios = vec![1.0, 0.5, 0.25];
        recipe.lods.distances = vec![8.0, 20.0, 50.0];
        recipe.material.preset_name = "chitin_scale".to_string();
        recipe.material.params.insert("wear".to_string(), 0.35);
        recipe
            .material
            .colors
            .insert("albedo".to_string(), [0.42, 0.58, 0.31]);
        recipe
    }

    fn sample_polystack_recipe() -> AssetRecipe {
        let base = HalfEdgeMesh::box_mesh(Vec3::new(0.6, 0.4, 0.5));
        let mut stack = ModifierStack::new(base);
        stack.push(Modifier::Bevel {
            width: 0.06,
            only_weighted: false,
        });
        stack.push(Modifier::Subdivide { levels: 2 });

        let mut recipe = AssetRecipe::new(
            "armor_chestplate",
            GeometrySource::PolyStack {
                stack,
                auto_smooth_deg: 35.0,
            },
        );
        recipe.retopo.enabled = false;
        recipe.lods.ratios = vec![1.0, 0.5, 0.25];
        recipe.lods.distances = vec![10.0, 30.0, 75.0];
        recipe
    }

    fn sample_kitbash_recipe() -> AssetRecipe {
        let mut assembly = KitbashAssembly::new();
        assembly.add_part(KitbashPart {
            name: "core".to_string(),
            pivot: Vec3::ZERO,
            mesh: HalfEdgeMesh::cylinder_with_rings(0.4, 1.0, 12, 3),
        });
        assembly.add_part(KitbashPart {
            name: "pauldron".to_string(),
            pivot: Vec3::ZERO,
            mesh: HalfEdgeMesh::box_mesh(Vec3::new(0.25, 0.25, 0.25)),
        });
        let root = assembly
            .add_node(AssemblyNode {
                name: "Torso".to_string(),
                part_name: "core".to_string(),
                parent: None,
                translation: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            })
            .expect("root node");
        assembly
            .add_node(AssemblyNode {
                name: "LeftPauldron".to_string(),
                part_name: "pauldron".to_string(),
                parent: Some(root),
                translation: Vec3::new(-0.65, 0.35, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            })
            .expect("left pauldron node");
        assembly
            .add_node(AssemblyNode {
                name: "RightPauldron".to_string(),
                part_name: "pauldron".to_string(),
                parent: Some(root),
                translation: Vec3::new(0.65, 0.35, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            })
            .expect("right pauldron node");

        let mut recipe = AssetRecipe::new(
            "mech_torso_kitbash",
            GeometrySource::Kitbash {
                assembly,
                auto_smooth_deg: 40.0,
            },
        );
        recipe.retopo.enabled = false;
        recipe.lods.ratios = vec![1.0, 0.6, 0.3];
        recipe.lods.distances = vec![12.0, 28.0, 65.0];
        recipe
    }

    #[test]
    fn hash_builder_canonicalizes_negative_zero_and_is_deterministic() {
        let mut h_pos = HashBuilder::new();
        h_pos
            .write_f32(0.0_f32)
            .write_vec3(Vec3::new(0.0, -0.0, 1.5))
            .write_str("alpha")
            .write_bool(true)
            .write_u32(42)
            .write_u64(99);

        let mut h_neg = HashBuilder::new();
        h_neg
            .write_f32(-0.0_f32)
            .write_vec3(Vec3::new(-0.0, 0.0, 1.5))
            .write_str("alpha")
            .write_bool(true)
            .write_u32(42)
            .write_u64(99);

        assert_eq!(h_pos.finish(), h_neg.finish());

        // Length-prefixed strings prevent boundary collisions.
        let mut h_ab_c = HashBuilder::new();
        h_ab_c.write_str("ab").write_str("c");
        let mut h_a_bc = HashBuilder::new();
        h_a_bc.write_str("a").write_str("bc");
        assert_ne!(h_ab_c.finish(), h_a_bc.finish());
    }

    #[test]
    fn sdf_recipe_first_compile_executes_all_stages_and_builds_monotonic_lods() {
        let recipe = sample_sdf_recipe();
        let mut cache = PipelineCache::new();
        let executor = BuiltinGeometryExecutor;

        let compiled = AssetPipeline::compile(&recipe, &mut cache, &executor)
            .expect("SDF recipe should compile");

        assert_eq!(compiled.name, "organic_creature");
        assert_eq!(compiled.report.stages.len(), StageKind::ALL_ORDERED.len());
        assert_eq!(
            compiled.report.stages_executed(),
            StageKind::ALL_ORDERED.to_vec()
        );
        assert!(compiled.report.stages_cached().is_empty());
        assert_eq!(cache.entry_count(), StageKind::ALL_ORDERED.len());

        assert!(compiled.high_poly.triangle_count() > 0);
        assert!(compiled.low_poly.triangle_count() > 0);
        assert!(compiled.low_poly.triangle_count() <= compiled.high_poly.triangle_count());
        assert_eq!(
            compiled.report.high_poly_triangles,
            compiled.high_poly.triangle_count()
        );
        assert_eq!(
            compiled.report.low_poly_triangles,
            compiled.low_poly.triangle_count()
        );

        let lod_counts = &compiled.report.lod_triangle_counts;
        assert_eq!(lod_counts.len(), 3);
        assert!(lod_counts[0] > 0);
        assert!(
            lod_counts[0] > lod_counts[1] && lod_counts[1] > lod_counts[2],
            "expected strictly decreasing LOD triangle counts, got {lod_counts:?}"
        );

        // Built-in GLB packager emits a valid glTF 2.0 binary header ("glTF").
        let glb = compiled
            .glb_bytes
            .as_ref()
            .expect("builtin GLB output expected");
        assert!(glb.len() >= 12);
        assert_eq!(&glb[0..4], b"glTF");
    }

    #[test]
    fn polystack_and_kitbash_recipes_compile_with_monotonic_lods() {
        let executor = BuiltinGeometryExecutor;

        let poly_recipe = sample_polystack_recipe();
        let mut poly_cache = PipelineCache::new();
        let poly_compiled = AssetPipeline::compile(&poly_recipe, &mut poly_cache, &executor)
            .expect("PolyStack recipe should compile");

        assert_eq!(
            poly_compiled.report.stages_executed(),
            StageKind::ALL_ORDERED.to_vec()
        );
        assert!(poly_compiled.high_poly.triangle_count() > 100);
        let poly_lods = &poly_compiled.report.lod_triangle_counts;
        assert_eq!(poly_lods.len(), 3);
        assert!(
            poly_lods[0] > poly_lods[1] && poly_lods[1] > poly_lods[2],
            "expected strictly decreasing PolyStack LODs, got {poly_lods:?}"
        );

        let kitbash_recipe = sample_kitbash_recipe();
        let mut kitbash_cache = PipelineCache::new();
        let kitbash_compiled =
            AssetPipeline::compile(&kitbash_recipe, &mut kitbash_cache, &executor)
                .expect("Kitbash recipe should compile");

        assert_eq!(
            kitbash_compiled.report.stages_executed(),
            StageKind::ALL_ORDERED.to_vec()
        );
        assert!(kitbash_compiled.high_poly.triangle_count() > 50);
        let kb_lods = &kitbash_compiled.report.lod_triangle_counts;
        assert_eq!(kb_lods.len(), 3);
        assert!(
            kb_lods[0] > kb_lods[1] && kb_lods[1] > kb_lods[2],
            "expected strictly decreasing Kitbash LODs, got {kb_lods:?}"
        );
    }

    #[test]
    fn second_compile_hits_100_percent_cache() {
        let recipe = sample_sdf_recipe();
        let mut cache = PipelineCache::new();
        let executor = BuiltinGeometryExecutor;

        let first =
            AssetPipeline::compile(&recipe, &mut cache, &executor).expect("first compile succeeds");
        assert_eq!(first.report.stages_executed().len(), 7);
        assert!(first.report.stages_cached().is_empty());

        let second = AssetPipeline::compile(&recipe, &mut cache, &executor)
            .expect("second compile succeeds");
        assert!(second.report.stages_executed().is_empty());
        assert_eq!(
            second.report.stages_cached(),
            StageKind::ALL_ORDERED.to_vec()
        );
        assert_eq!(second.high_poly, first.high_poly);
        assert_eq!(second.low_poly, first.low_poly);
        assert_eq!(second.lod_chain, first.lod_chain);
        assert_eq!(second.glb_bytes, first.glb_bytes);
    }

    #[test]
    fn tweaking_only_material_reexecutes_only_material_and_glb() {
        let mut recipe = sample_sdf_recipe();
        let mut cache = PipelineCache::new();
        let executor = BuiltinGeometryExecutor;

        AssetPipeline::compile(&recipe, &mut cache, &executor).expect("initial compile");

        recipe.material.params.insert("wear".to_string(), 0.85);
        recipe.material.revision_tag += 1;

        let second =
            AssetPipeline::compile(&recipe, &mut cache, &executor).expect("incremental compile");

        assert_eq!(
            second.report.stages_executed(),
            vec![StageKind::MaterialCook, StageKind::GlbPackage]
        );
        assert_eq!(
            second.report.stages_cached(),
            vec![
                StageKind::SourceGeometry,
                StageKind::RetopoAndUv,
                StageKind::HighToLowBake,
                StageKind::RigAndCorrectives,
                StageKind::SkinAwareLods,
            ]
        );
    }

    #[test]
    fn tweaking_only_lods_reexecutes_only_lods_and_glb() {
        let mut recipe = sample_polystack_recipe();
        let mut cache = PipelineCache::new();
        let executor = BuiltinGeometryExecutor;

        AssetPipeline::compile(&recipe, &mut cache, &executor).expect("initial compile");

        recipe.lods.ratios = vec![1.0, 0.4, 0.15];

        let second =
            AssetPipeline::compile(&recipe, &mut cache, &executor).expect("incremental compile");

        assert_eq!(
            second.report.stages_executed(),
            vec![StageKind::SkinAwareLods, StageKind::GlbPackage]
        );
        assert_eq!(
            second.report.stages_cached(),
            vec![
                StageKind::SourceGeometry,
                StageKind::RetopoAndUv,
                StageKind::HighToLowBake,
                StageKind::MaterialCook,
                StageKind::RigAndCorrectives,
            ]
        );
    }

    #[test]
    fn tweaking_source_invalidates_all_downstream_stages_and_json_roundtrip_preserves_hashes() {
        let mut recipe = sample_sdf_recipe();
        let hashes_before_json = recipe.stage_hashes();

        // JSON round-trip preserves exact recipe equality and every single StageHash.
        let json = serde_json::to_string_pretty(&recipe).expect("serialize AssetRecipe to JSON");
        let decoded: AssetRecipe =
            serde_json::from_str(&json).expect("deserialize AssetRecipe from JSON");
        assert_eq!(decoded, recipe);
        assert_eq!(decoded.stage_hashes(), hashes_before_json);

        // Also verify PolyStack and Kitbash recipes JSON round-trip with identical hashes.
        for extra in [sample_polystack_recipe(), sample_kitbash_recipe()] {
            let expected = extra.stage_hashes();
            let raw = serde_json::to_string(&extra).expect("serialize recipe");
            let back: AssetRecipe = serde_json::from_str(&raw).expect("deserialize recipe");
            assert_eq!(back.stage_hashes(), expected);
        }

        let mut cache = PipelineCache::new();
        let executor = BuiltinGeometryExecutor;
        AssetPipeline::compile(&recipe, &mut cache, &executor).expect("initial compile");

        // Mutate source geometry -> all 7 stages must re-execute.
        if let GeometrySource::Sdf {
            ref mut voxel_size, ..
        } = recipe.source
        {
            *voxel_size = 0.16;
        }
        let hashes_after_edit = recipe.stage_hashes();
        for stage in StageKind::ALL_ORDERED {
            assert_ne!(
                hashes_before_json[&stage], hashes_after_edit[&stage],
                "stage {stage} hash should change after source geometry edit"
            );
        }

        let recompiled =
            AssetPipeline::compile(&recipe, &mut cache, &executor).expect("recompile after source");
        assert_eq!(
            recompiled.report.stages_executed(),
            StageKind::ALL_ORDERED.to_vec()
        );
        assert!(recompiled.report.stages_cached().is_empty());
    }

    #[test]
    fn cache_invalidate_and_clear_control_reexecution() {
        let recipe = sample_polystack_recipe();
        let mut cache = PipelineCache::new();
        let executor = BuiltinGeometryExecutor;

        AssetPipeline::compile(&recipe, &mut cache, &executor).expect("initial compile");
        assert_eq!(cache.entry_count(), 7);

        cache.invalidate(StageKind::MaterialCook);
        assert_eq!(cache.entry_count(), 6);

        let partial = AssetPipeline::compile(&recipe, &mut cache, &executor)
            .expect("recompile single invalidated stage");
        assert_eq!(
            partial.report.stages_executed(),
            vec![StageKind::MaterialCook]
        );
        assert_eq!(partial.report.stages_cached().len(), 6);

        cache.clear();
        assert_eq!(cache.entry_count(), 0);
    }

    #[test]
    fn custom_stage_executor_hooks_receive_upstream_artifacts() {
        struct CustomExecutor;

        impl PipelineStageExecutor for CustomExecutor {
            fn run_high_to_low_bake(
                &self,
                _high_poly: &MeshArtifact,
                _low_poly: &MeshArtifact,
                spec: &BakeStageSpec,
            ) -> Result<Option<GeometryMasks>, String> {
                if !spec.enabled {
                    return Ok(None);
                }
                Ok(Some(GeometryMasks::flat(8, 8)))
            }

            fn run_material_cook(
                &self,
                masks: Option<&GeometryMasks>,
                _spec: &MaterialStageSpec,
            ) -> Result<Option<BakedPbrMaps>, String> {
                let m = masks.ok_or_else(|| "expected geometry masks".to_string())?;
                let pixels = (m.width * m.height) as usize;
                Ok(Some(BakedPbrMaps {
                    width: m.width,
                    height: m.height,
                    albedo_rgba8: vec![200; pixels * 4],
                    metallic_roughness_rgba8: vec![128; pixels * 4],
                    height_field: vec![0.0; pixels],
                    normal_strength: 1.0,
                }))
            }
        }

        let mut recipe = sample_polystack_recipe();
        recipe.bake.enabled = true;
        let mut cache = PipelineCache::new();
        let compiled = AssetPipeline::compile(&recipe, &mut cache, &CustomExecutor)
            .expect("custom executor compile");

        assert!(compiled.geometry_masks.is_some());
        let pbr = compiled.baked_pbr.expect("expected baked PBR maps");
        assert_eq!(pbr.width, 8);
        assert_eq!(pbr.height, 8);
    }

    #[test]
    fn tweaking_only_rig_or_bake_invalidates_exact_downstream_subgraphs() {
        let mut recipe = sample_polystack_recipe();
        let mut cache = PipelineCache::new();
        let executor = BuiltinGeometryExecutor;

        AssetPipeline::compile(&recipe, &mut cache, &executor).expect("initial compile");

        // Tweaking only rig invalidates RigAndCorrectives, SkinAwareLods, and GlbPackage.
        recipe.rig.enabled = true;
        recipe.rig.template_name = "biped".to_string();
        recipe.rig.scale = 1.1;
        let after_rig =
            AssetPipeline::compile(&recipe, &mut cache, &executor).expect("compile after rig edit");
        assert_eq!(
            after_rig.report.stages_executed(),
            vec![
                StageKind::RigAndCorrectives,
                StageKind::SkinAwareLods,
                StageKind::GlbPackage,
            ]
        );
        assert_eq!(
            after_rig.report.stages_cached(),
            vec![
                StageKind::SourceGeometry,
                StageKind::RetopoAndUv,
                StageKind::HighToLowBake,
                StageKind::MaterialCook,
            ]
        );

        // Tweaking only bake invalidates HighToLowBake, MaterialCook, and GlbPackage.
        recipe.bake.ao_samples = 32;
        let after_bake = AssetPipeline::compile(&recipe, &mut cache, &executor)
            .expect("compile after bake edit");
        assert_eq!(
            after_bake.report.stages_executed(),
            vec![
                StageKind::HighToLowBake,
                StageKind::MaterialCook,
                StageKind::GlbPackage,
            ]
        );
        assert_eq!(
            after_bake.report.stages_cached(),
            vec![
                StageKind::SourceGeometry,
                StageKind::RetopoAndUv,
                StageKind::RigAndCorrectives,
                StageKind::SkinAwareLods,
            ]
        );
    }

    #[test]
    fn tweaking_only_retopo_reuses_source_geometry() {
        let mut recipe = sample_sdf_recipe();
        let mut cache = PipelineCache::new();
        let executor = BuiltinGeometryExecutor;

        AssetPipeline::compile(&recipe, &mut cache, &executor).expect("initial compile");

        recipe.retopo.target_triangles = 180;
        let after_retopo = AssetPipeline::compile(&recipe, &mut cache, &executor)
            .expect("compile after retopo edit");

        assert_eq!(
            after_retopo.report.stages_cached(),
            vec![StageKind::SourceGeometry]
        );
        assert_eq!(
            after_retopo.report.stages_executed(),
            vec![
                StageKind::RetopoAndUv,
                StageKind::HighToLowBake,
                StageKind::MaterialCook,
                StageKind::RigAndCorrectives,
                StageKind::SkinAwareLods,
                StageKind::GlbPackage,
            ]
        );
    }

    #[test]
    fn multires_geometry_source_compiles_through_dag_and_invalidates_deterministically() {
        let base_mesh = HalfEdgeMesh::box_mesh(Vec3::new(0.6, 0.6, 0.6));
        let stamps = vec![
            MultiresStampSpec {
                center: Vec3::new(0.0, 0.6, 0.0),
                extent: 0.45,
                strength: 0.14,
                alpha: MultiresAlphaKind::SoftDome,
                level: 2,
            },
            MultiresStampSpec {
                center: Vec3::new(0.6, 0.0, 0.0),
                extent: 0.45,
                strength: 0.08,
                alpha: MultiresAlphaKind::Scales,
                level: 2,
            },
            MultiresStampSpec {
                center: Vec3::new(-0.6, 0.0, 0.0),
                extent: 0.45,
                strength: 0.09,
                alpha: MultiresAlphaKind::RivetRing,
                level: 2,
            },
            MultiresStampSpec {
                center: Vec3::new(0.0, 0.0, 0.6),
                extent: 0.4,
                strength: -0.07,
                alpha: MultiresAlphaKind::CreaseLine,
                level: 2,
            },
        ];

        let mut recipe = AssetRecipe::new(
            "sculpted_pauldron",
            GeometrySource::Multires {
                base_mesh: base_mesh.clone(),
                subdivision_levels: 2,
                stamps,
                strokes: Vec::new(),
            },
        );
        recipe.retopo.enabled = false;
        recipe.lods.ratios = vec![1.0, 0.5, 0.25];
        recipe.lods.distances = vec![10.0, 25.0, 60.0];

        // JSON round-trip preserves exact recipe equality and every StageHash.
        let hashes_initial = recipe.stage_hashes();
        let raw = serde_json::to_string(&recipe).expect("serialize multires recipe");
        let decoded: AssetRecipe = serde_json::from_str(&raw).expect("deserialize multires recipe");
        assert_eq!(decoded, recipe);
        assert_eq!(decoded.stage_hashes(), hashes_initial);

        let mut cache = PipelineCache::new();
        let executor = BuiltinGeometryExecutor;
        let compiled = AssetPipeline::compile(&recipe, &mut cache, &executor)
            .expect("multires recipe should compile");

        // 12-triangle box Cage -> 2 levels of 1-to-4 Loop subdivision = 192 triangles.
        assert_eq!(compiled.high_poly.triangle_count(), 192);
        assert_eq!(
            compiled.report.stages_executed(),
            StageKind::ALL_ORDERED.to_vec()
        );

        // Verify stamps actually displaced vertices compared to an unstamped multires mesh.
        let unstamped = evaluate_source_geometry(&GeometrySource::Multires {
            base_mesh,
            subdivision_levels: 2,
            stamps: Vec::new(),
            strokes: Vec::new(),
        })
        .expect("unstamped multires should evaluate");
        assert_eq!(
            unstamped.positions.len(),
            compiled.high_poly.positions.len()
        );
        let max_disp = unstamped
            .positions
            .iter()
            .zip(&compiled.high_poly.positions)
            .map(|(a, b)| a.distance(*b))
            .fold(0.0_f32, f32::max);
        assert!(
            max_disp > 1e-3,
            "expected multires stamps to displace finest surface, max_disp={max_disp}"
        );

        // Second compile with identical recipe hits 100% cache.
        let cached_run = AssetPipeline::compile(&recipe, &mut cache, &executor)
            .expect("cached multires compile");
        assert!(cached_run.report.stages_executed().is_empty());
        assert_eq!(
            cached_run.report.stages_cached(),
            StageKind::ALL_ORDERED.to_vec()
        );

        // Convert compiled asset into a StreamingAssetBundle and verify telemetry & serde.
        let hints = PbrSurfaceHints {
            clearcoat_factor: 0.4,
            clearcoat_roughness: 0.15,
            ..PbrSurfaceHints::default()
        };
        let bundle = compiled.to_streaming_bundle(&ProxyBuildConfig::default(), hints);
        assert_eq!(bundle.name, "sculpted_pauldron");
        assert_eq!(bundle.lods.len(), compiled.lod_chain.levels().len());
        assert!(!bundle.collision_proxy.convex_hull.points.is_empty());
        assert!(!bundle.collision_proxy.compound_boxes.is_empty());
        for entry in &bundle.lods {
            assert!(entry.triangle_count > 0);
            assert!(entry.estimated_bytes > 0);
            assert!(entry.acmr_after <= entry.acmr_before + 1e-4);
        }
        let bundle_json = serde_json::to_string(&bundle).expect("serialize bundle");
        let bundle_back: StreamingAssetBundle =
            serde_json::from_str(&bundle_json).expect("deserialize bundle");
        assert_eq!(bundle_back, bundle);

        // Mutating a stamp invalidates SourceGeometry and every downstream stage deterministically.
        if let GeometrySource::Multires { ref mut stamps, .. } = recipe.source {
            stamps[0].strength = 0.22;
        }
        let hashes_after = recipe.stage_hashes();
        for stage in StageKind::ALL_ORDERED {
            assert_ne!(
                hashes_initial[&stage], hashes_after[&stage],
                "expected stage {stage} hash to change after stamp mutation"
            );
        }
        let recompiled = AssetPipeline::compile(&recipe, &mut cache, &executor)
            .expect("recompile after stamp edit");
        assert_eq!(
            recompiled.report.stages_executed(),
            StageKind::ALL_ORDERED.to_vec()
        );
        assert!(recompiled.report.stages_cached().is_empty());
    }

    #[test]
    fn multires_curve_strokes_displace_and_keep_legacy_stamps() {
        use crate::sculpt_stroke::{
            MultiresStrokeSpec, SculptBrushKind, StrokeAlpha, StrokeCurveKind, StrokePoint,
        };

        let base_mesh = HalfEdgeMesh::box_mesh(Vec3::new(0.5, 0.5, 0.5));
        let stamps = vec![MultiresStampSpec {
            center: Vec3::new(0.0, 0.5, 0.0),
            extent: 0.3,
            strength: 0.05,
            alpha: MultiresAlphaKind::SoftDome,
            level: 2,
        }];
        let strokes = vec![MultiresStrokeSpec {
            brush: SculptBrushKind::Clay,
            curve: StrokeCurveKind::Spline,
            points: vec![
                StrokePoint {
                    position: Vec3::new(0.2, -0.15, 0.5),
                    radius: 0.16,
                    pressure: 1.0,
                },
                StrokePoint {
                    position: Vec3::new(0.28, 0.18, 0.5),
                    radius: 0.14,
                    pressure: 0.85,
                },
            ],
            strength: 0.05,
            spacing: 0.3,
            alpha: StrokeAlpha::Wrinkle {
                frequency: 4.0,
                angle_radians: 0.0,
            },
            mirror: Some(SymmetryAxis::X),
            level: 2,
        }];

        let stamped_only = evaluate_source_geometry(&GeometrySource::Multires {
            base_mesh: base_mesh.clone(),
            subdivision_levels: 2,
            stamps: stamps.clone(),
            strokes: Vec::new(),
        })
        .expect("legacy stamps should still evaluate");
        let with_strokes = evaluate_source_geometry(&GeometrySource::Multires {
            base_mesh,
            subdivision_levels: 2,
            stamps,
            strokes,
        })
        .expect("curve strokes should evaluate");
        assert_eq!(stamped_only.positions.len(), with_strokes.positions.len());
        let max_disp = stamped_only
            .positions
            .iter()
            .zip(&with_strokes.positions)
            .map(|(a, b)| a.distance(*b))
            .fold(0.0_f32, f32::max);
        assert!(
            max_disp > 1e-3,
            "curve strokes should further displace a stamped multires mesh, max_disp={max_disp}"
        );
    }

    #[test]
    fn unrigged_textured_glb_exports_valid_vec4_tangents() {
        let mut recipe = sample_polystack_recipe();
        recipe.bake.enabled = false;
        recipe.material.preset_name = "worn_robot_armor".to_string();
        recipe
            .material
            .params
            .insert("texture_width".to_string(), 16.0);
        recipe
            .material
            .params
            .insert("texture_height".to_string(), 16.0);

        let mut cache = PipelineCache::new();
        let executor = FullPipelineExecutor::new();
        let compiled = AssetPipeline::compile(&recipe, &mut cache, &executor)
            .expect("full pipeline unrigged textured compile");

        let glb = compiled
            .glb_bytes
            .as_ref()
            .expect("expected packaged textured GLB");
        assert!(glb.len() >= 28);
        assert_eq!(&glb[0..4], b"glTF");

        // Parse GLB JSON and BIN chunks.
        let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
        assert_eq!(&glb[16..20], b"JSON");
        let json_start = 20;
        let json_end = json_start + json_len;
        let doc: Value =
            serde_json::from_slice(&glb[json_start..json_end]).expect("valid glTF JSON chunk");

        let bin_len = u32::from_le_bytes([
            glb[json_end],
            glb[json_end + 1],
            glb[json_end + 2],
            glb[json_end + 3],
        ]) as usize;
        assert_eq!(&glb[json_end + 4..json_end + 8], b"BIN\0");
        let bin = &glb[json_end + 8..json_end + 8 + bin_len];

        // Verify primitive exposes POSITION, NORMAL, TEXCOORD_0, and TANGENT.
        let prim = &doc["meshes"][0]["primitives"][0];
        let attrs = &prim["attributes"];
        assert!(attrs["POSITION"].is_u64());
        assert!(attrs["NORMAL"].is_u64());
        assert!(attrs["TEXCOORD_0"].is_u64());
        let tan_acc_idx = attrs["TANGENT"]
            .as_u64()
            .expect("TANGENT attribute must be exported") as usize;
        let norm_acc_idx = attrs["NORMAL"].as_u64().expect("NORMAL accessor") as usize;

        let tan_acc = &doc["accessors"][tan_acc_idx];
        assert_eq!(tan_acc["type"], "VEC4");
        assert_eq!(tan_acc["componentType"], 5126);
        let vert_count = tan_acc["count"].as_u64().expect("TANGENT count") as usize;
        assert!(vert_count > 0);

        let tan_view_idx = tan_acc["bufferView"].as_u64().expect("TANGENT view") as usize;
        let tan_view = &doc["bufferViews"][tan_view_idx];
        let tan_offset = tan_view["byteOffset"].as_u64().unwrap() as usize;
        let tan_len = tan_view["byteLength"].as_u64().unwrap() as usize;
        assert_eq!(tan_len, vert_count * 16);

        let norm_acc = &doc["accessors"][norm_acc_idx];
        let norm_view_idx = norm_acc["bufferView"].as_u64().expect("NORMAL view") as usize;
        let norm_view = &doc["bufferViews"][norm_view_idx];
        let norm_offset = norm_view["byteOffset"].as_u64().unwrap() as usize;

        for i in 0..vert_count {
            let tb = &bin[tan_offset + i * 16..tan_offset + (i + 1) * 16];
            let tx = f32::from_le_bytes([tb[0], tb[1], tb[2], tb[3]]);
            let ty = f32::from_le_bytes([tb[4], tb[5], tb[6], tb[7]]);
            let tz = f32::from_le_bytes([tb[8], tb[9], tb[10], tb[11]]);
            let tw = f32::from_le_bytes([tb[12], tb[13], tb[14], tb[15]]);

            assert!(
                tx.is_finite() && ty.is_finite() && tz.is_finite() && tw.is_finite(),
                "non-finite tangent at vertex {i}"
            );
            let t = Vec3::new(tx, ty, tz);
            assert!(
                (t.length() - 1.0).abs() < 1e-4,
                "tangent xyz must be unit length at vertex {i}, got {}",
                t.length()
            );
            assert!(
                tw == 1.0 || tw == -1.0,
                "tangent handedness w must be +/-1.0 at vertex {i}, got {tw}"
            );

            let nb = &bin[norm_offset + i * 12..norm_offset + (i + 1) * 12];
            let n = Vec3::new(
                f32::from_le_bytes([nb[0], nb[1], nb[2], nb[3]]),
                f32::from_le_bytes([nb[4], nb[5], nb[6], nb[7]]),
                f32::from_le_bytes([nb[8], nb[9], nb[10], nb[11]]),
            )
            .normalize_or(Vec3::Y);
            assert!(
                t.dot(n).abs() < 1e-3,
                "tangent must be orthogonal to normal at vertex {i}, dot={}",
                t.dot(n)
            );
        }

        // Verify compute_vertex_tangents preserves both +1.0 and -1.0 handedness.
        let pos = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let nrm = vec![Vec3::Z; 3];
        let uv_pos = vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        let uv_mirrored = vec![[1.0, 0.0], [0.0, 0.0], [1.0, 1.0]];
        let t_pos = compute_vertex_tangents(&pos, &nrm, &uv_pos, &[0, 1, 2]);
        let t_neg = compute_vertex_tangents(&pos, &nrm, &uv_mirrored, &[0, 1, 2]);
        assert_eq!(t_pos[0][3], 1.0);
        assert_eq!(t_neg[0][3], -1.0);
    }

    #[test]
    fn streaming_bundle_packages_real_multi_lod_textured_glbs_for_static_and_rigged_assets() {
        let mut static_recipe = sample_polystack_recipe();
        static_recipe.bake.enabled = false;
        static_recipe.material.preset_name = "worn_robot_armor".to_string();
        static_recipe
            .material
            .params
            .insert("texture_width".to_string(), 16.0);
        static_recipe
            .material
            .params
            .insert("texture_height".to_string(), 16.0);
        static_recipe.lods.ratios = vec![1.0, 0.5, 0.25];
        static_recipe.lods.distances = vec![10.0, 25.0, 60.0];

        let mut cache = PipelineCache::new();
        let executor = FullPipelineExecutor::new();
        let compiled = AssetPipeline::compile(&static_recipe, &mut cache, &executor)
            .expect("textured static recipe compile");
        let hints = PbrSurfaceHints {
            clearcoat_factor: 0.35,
            clearcoat_roughness: 0.15,
            ..PbrSurfaceHints::default()
        };
        let bundle = compiled.to_streaming_bundle(&ProxyBuildConfig::default(), hints);

        assert_eq!(bundle.lods.len(), 3);
        assert_eq!(bundle.lod_glbs.len(), 3);
        assert_eq!(
            bundle.glb_bytes.as_deref(),
            Some(bundle.lod_glbs[0].as_slice())
        );

        for (lod_idx, entry) in bundle.lods.iter().enumerate() {
            let glb = bundle
                .glb_for_lod(lod_idx)
                .expect("every LOD must emit a non-empty GLB");
            assert_eq!(&glb[0..4], b"glTF");
            assert_eq!(bundle.lod_payload_bytes(lod_idx), glb.len());
            assert!(entry.estimated_bytes > glb.len());
            let parsed = rndr_motion::Model::read(glb.to_vec())
                .expect("each LOD GLB must parse cleanly with rndr_motion::Model::read");
            assert!(parsed.has_pictures());
            assert_eq!(parsed.bone_names().len(), 1);
        }

        // Clamping beyond the last LOD returns coarsest LOD payload.
        assert_eq!(bundle.glb_for_lod(99), bundle.glb_for_lod(2));
        assert!(
            bundle.lods[0].estimated_bytes > bundle.lods[1].estimated_bytes
                && bundle.lods[1].estimated_bytes > bundle.lods[2].estimated_bytes,
            "expected strictly decreasing estimated_bytes across LODs: {:?}",
            bundle
                .lods
                .iter()
                .map(|l| l.estimated_bytes)
                .collect::<Vec<_>>()
        );
        assert!(
            bundle.lod_payload_bytes(0) > bundle.lod_payload_bytes(1)
                && bundle.lod_payload_bytes(1) > bundle.lod_payload_bytes(2),
            "expected strictly decreasing GLB byte sizes across LODs: {} > {} > {}",
            bundle.lod_payload_bytes(0),
            bundle.lod_payload_bytes(1),
            bundle.lod_payload_bytes(2),
        );

        // Rigged asset also packages multi-LOD skinned GLBs with skeleton + textures intact.
        let mut rigged_recipe = static_recipe;
        rigged_recipe.name = "rigged_streaming_mech".to_string();
        rigged_recipe.rig = RigStageSpec {
            enabled: true,
            template_name: "asymmetric_mech".to_string(),
            scale: 1.0,
            revision_tag: 1,
        };
        let rigged_compiled = AssetPipeline::compile(&rigged_recipe, &mut cache, &executor)
            .expect("rigged recipe compile");
        let rigged_bundle =
            rigged_compiled.to_streaming_bundle(&ProxyBuildConfig::default(), hints);
        assert_eq!(rigged_bundle.lods.len(), 3);
        assert_eq!(rigged_bundle.lod_glbs.len(), 3);
        for lod_idx in 0..3 {
            let glb = rigged_bundle
                .glb_for_lod(lod_idx)
                .expect("rigged LOD GLB expected");
            let parsed = rndr_motion::Model::read(glb.to_vec())
                .expect("rigged LOD GLB must parse cleanly with rndr_motion::Model::read");
            assert!(parsed.has_pictures());
            assert!(
                parsed.bone_names().len() > 1,
                "rigged LOD {lod_idx} must preserve skeleton bones"
            );
        }
    }
}
