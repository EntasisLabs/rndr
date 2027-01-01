//! Headless 3D asset production pipeline for `rndr`.
//!
//! `rndr_pipeline` provides deterministic, GPU-free 3D authoring and asset
//! compilation tools that interoperate directly with [`rndr_motion`] and
//! [`rndr_character`]:
//!
//! - [`sdf_sculpt`]: sparse chunked voxel SDF remeshing, smooth organic CSG,
//!   Surface Nets manifold extraction, multiresolution displacement layers, and
//!   procedural brush alphas.
//! - [`sculpt_stroke`]: curve-driven clay/inflate/pinch/crease/smooth/flatten
//!   brushes with mirror symmetry and creature-skin alphas.
//! - [`poly_edit`]: production half-edge topology ([`HalfEdgeMesh`]), edge loop
//!   and ring tools, inset/extrude/bridge/weld/bevel, hard normals,
//!   non-destructive [`ModifierStack`], and [`KitbashAssembly`] over
//!   [`rndr_motion::Form`].
//! - [`hard_surface`]: interlocking chain links, rope/strap/belt sweeps along a
//!   spline or helix, weather (chips, dents, roughness), relief carving, and
//!   torn cloth hems.
//! - [`bake`]: feature-guided auto-retopology ([`auto_retopologize`]),
//!   conformal UV unwrapping with 90°-rotated skyline packing
//!   ([`unwrap_and_pack_uvs_with_options`], [`compute_uv_stretch`]),
//!   2×2 RGSS supersampled BVH high-to-low ray baking
//!   ([`bake_high_to_low_with_options`], bent normals, signed displacement,
//!   [`rndr_motion::GeometryMasks`]), and MikkTSpace-style vertex tangents
//!   ([`compute_vertex_tangents`]).
//! - [`bundle`]: Forsyth linear-speed vertex-cache optimization
//!   ([`optimize_vertex_cache`], [`compute_acmr`]), automatic convex-hull and
//!   compound-box physics collision proxies ([`CollisionProxy`]), and multi-LOD
//!   [`StreamingAssetBundle`] descriptors.
//! - [`material_stack`]: Substance-style geometry-aware PBR [`MaterialStack`]s,
//!   [`SmartMask`]s, decals, weave generators, and painted [`CustomMaskBitmap`]s
//!   compiling into [`rndr_motion::MaterialGraph`].
//! - [`creature`]: arbitrary [`SkeletonTemplate`]s (quadruped, winged dragon,
//!   serpentine, asymmetric mech, custom limbs), procedural [`AnatomyKind`]
//!   attachments, auto-skinning, pose-space corrective shapes, and deterministic
//!   PBD [`ClothSimulator`] compiling into [`rndr_character::Character`] (`.glb`).
//! - [`recipe`]: Merkle-hashed incremental 7-stage [`AssetRecipe`] DAG
//!   (including [`GeometrySource::Multires`]), [`PipelineCache`],
//!   [`AssetPipeline`], and [`FullPipelineExecutor`].
//! - [`env_kit`]: terrain-conforming spline roads/stairs/fences/docks,
//!   Voronoi-fractured coastal rock formations, split-roof thatch cottages,
//!   structural timber kits, and weathered stone ruins.
//! - [`clutter`]: declarative `scatter_clutter` micro-clutter, wall/curb seam
//!   dressing, dockside cargo, and shallow-cove seabed props.
//! - [`party_gear`]: articulated, naturally posed medieval CRPG heroes and
//!   raiders with layered cloaks, armor, and class weapons/shields.

#![deny(missing_docs)]

pub mod asset_view;
pub mod bake;
pub mod bundle;
pub mod clutter;
pub mod creature;
pub mod detail_maps;
pub mod env_kit;
pub mod hard_surface;
pub mod material_stack;
pub mod party_gear;
pub mod poly_edit;
pub mod recipe;
pub mod sculpt_stroke;
pub mod sculpt_surface;
pub mod sdf_sculpt;

pub use asset_view::{cinematic_asset_scene, fit_asset_camera, mesh_bounds, AssetView};
pub use bake::{
    auto_retopologize, bake_high_to_low, bake_high_to_low_with_options, bake_memory_pool_bytes,
    bake_memory_pool_waiters, bake_memory_reserved_bytes, check_bake_memory_budget,
    compute_uv_stretch, compute_vertex_tangents, estimate_bake_memory_bytes,
    geometry_masks_from_mesh, reserve_bake_memory, resolve_bake_memory_budget,
    resolve_bake_tile_size, set_bake_memory_pool_bytes, unwrap_and_pack_uvs,
    unwrap_and_pack_uvs_with_options, BakeConfig, BakeMemoryReservation, BakeQualityOptions,
    BakeTriMesh, BakedMeshMaps, DensityMask, GuideCurve, RetopoConfig, RetopoResult, UvChartInfo,
    UvPackOptions, UvPackingMode, UvUnwrapConfig, UvUnwrapResult, BAKED_MAPS_BYTES_PER_TEXEL,
    BAKE_COMPILE_BYTES_PER_TEXEL, BAKE_MEMORY_POOL_ENV, DEFAULT_BAKE_MEMORY_BUDGET,
    DEFAULT_BAKE_MEMORY_POOL_BYTES, GEOMETRY_MASK_BYTES_PER_TEXEL,
};
pub use bundle::{
    build_compound_box_proxy, build_convex_hull_proxy, compute_acmr, optimize_vertex_cache,
    CollisionProxy, CompoundBoxPart, ConvexHullProxy, PbrSurfaceHints, ProxyBuildConfig,
    StreamingAssetBundle, StreamingLodEntry,
};
pub use clutter::{
    scatter_clutter, ClutterInstance, ClutterPropKind, ClutterScatterOutput, ClutterScatterSpec,
    ClutterZone,
};
pub use creature::{
    build_corrective_shape_key, compute_auto_weights, evaluate_corrective_weight,
    generate_anatomy_mesh, AnatomyAttachment, AnatomyKind, AnatomyMesh, BoneSpec, ClothCollider,
    ClothGrid, ClothSimConfig, ClothSimulator, CorrectiveShapeSpec, CreatureBaseMesh,
    CreatureBuilder, CreatureMaterialSpec, LimbSpec, SkeletonTemplate, SkinBindConfig,
};
pub use detail_maps::{embed_bake_detail_maps, RNDR_BAKE_MAPS_EXTRAS_KEY};
pub use env_kit::{
    build_coastal_village_kit, build_rock_formation, build_spline_dock, build_spline_fence,
    build_spline_road, build_spline_stairs, build_stone_ruins, build_thatch_cottage,
    build_timber_structure, CoastalVillageKit, EnvAssetGlb, EnvDecalKind, EnvDecalSpec,
    PlacedEnvAsset, RockFormationBuild, RockFormationSpec, RoofCutawayBounds, RuinsKind,
    SplineDockBuild, SplineDockSpec, SplineFenceBuild, SplineFenceSpec, SplineRoadBuild,
    SplineRoadSpec, SplineSample, SplineStairsBuild, SplineStairsSpec, StoneRuinsBuild,
    StoneRuinsSpec, ThatchCottageBuild, ThatchCottageSpec, TimberStructureBuild,
    TimberStructureKind, TimberStructureSpec, WorldSpline,
};
pub use hard_surface::{
    apply_carve, apply_weather, build_chain_mesh, decode_height_png, tear_cloth_mesh,
    wrap_helix_path, CarveMode, CarvePattern, CarveSpec, ChainKind, ChainSpec, MeshBounds,
    WeatherSpec,
};
pub use material_stack::{
    CustomMaskBitmap, LayerSurface, LinearRgb, MaterialLayer, MaterialStack, SmartMask,
    StackBlendMode,
};
pub use party_gear::{
    mount_geared_character, reposition_geared_character, CharacterStance, GearedCharacterSpec,
    HeroArchetype, MountedCharacterRig,
};
pub use poly_edit::{
    AssemblyNode, EdgeAttrs, EdgeId, FaceId, HalfEdge, HalfEdgeId, HalfEdgeMesh, KitbashAssembly,
    KitbashPart, Modifier, ModifierStack, PolyEdge, PolyFace, PolyVertex, RenderTriMesh,
    SymmetryAxis, VertId,
};
pub use recipe::{
    AssetPipeline, AssetRecipe, BakeStageResult, BakeStageSpec, BuiltinGeometryExecutor,
    CompileReport, CompiledAsset, FullPipelineExecutor, GeometrySource, HashBuilder, LodStageSpec,
    MaterialSlotSpec, MaterialStageSpec, MeshArtifact, MultiresAlphaKind, MultiresStampSpec,
    PipelineCache, PipelineStageExecutor, RetopoStageSpec, RigArtifact, RigStageSpec, StageHash,
    StageKind, StagePayload, StageRunRecord,
};
pub use sculpt_stroke::{
    apply_stroke, apply_strokes, decode_grayscale_alpha_png, load_grayscale_alpha_png,
    MultiresStrokeSpec, SculptBrushKind, StrokeAlpha, StrokeCurveKind, StrokePoint,
};
pub use sculpt_surface::{
    build_chain_run, build_sculpt_surface, extract_dual_contour, merge_extracted_meshes,
    project_point_to_sdf, ChainRunSpec, SculptSurfaceSpec, DEFAULT_SCULPT_VERTEX_BUDGET,
    MAX_SCULPT_VERTEX_BUDGET,
};
pub use sdf_sculpt::{
    extract_surface_mesh, extract_surface_nets, ExtractedMesh, MultiresAlpha, MultiresLevel,
    MultiresSculpt, SdfBoolOp, SdfDisplacement, SdfField, SdfMirror, SdfNode, SdfNoiseKind,
    SdfPrimitive, SdfTransform, SparseSdfGrid, CHUNK_DIM,
};
