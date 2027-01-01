# `rndr_pipeline`

Headless 3D asset production pipeline for `rndr` — bridging organic high-density sculpting, production hard-surface modeling, guided retopology/UV/high-to-low baking, geometry-aware PBR material stacks, arbitrary creature/mech rigging, and Merkle-hashed incremental DAG compilation into game-ready `.glb` assets.

## Architecture

### Wave 1 — Sculpting & Production Hard-Surface Modeling
- **`sdf_sculpt`**: Sparse chunked voxel SDF remeshing (analytic primitives + smooth CSG unions/subtractions for organic body/horn/limb merges), Surface Nets extraction with analytic SDF normals, multiresolution displacement layers, and brush alpha stamps.
- **`sculpt_stroke`**: Curve strokes on a multires stack (`MultiresStrokeSpec`) with clay, inflate, pinch, crease, smooth, and flatten brushes, optional axis mirroring, procedural wrinkle/crack/pore/scar alphas, and grayscale PNG masks.
- **`poly_edit`**: Production half-edge mesh topology (`HalfEdgeMesh`) with edge loops/rings, inset, extrude, bridge, weld, per-edge bevel weights, UV seams, hard/weighted normals, non-destructive `ModifierStack`, kitbash hierarchy/pivots, and `rndr_motion::Form` / `Design` CAD bridging.

### Wave 2 — Baking, Geometry-Aware Materials, Creature Rigging & Incremental DAG
- **`bake`**: Guided auto-retopology (`auto_retopologize` with `GuideCurve` and `DensityMask` protection + BVH closest-point projection), conformal angle/stretch-relaxed UV unwrapping and 90°-rotated skyline island packing (`unwrap_and_pack_uvs_with_options`, `compute_uv_stretch`), 2×2 RGSS supersampled flat-BVH high-to-low ray baking (`bake_high_to_low_with_options` → tangent normals, world normals/positions, bent normals, signed displacement, curvature, Fibonacci-hemisphere AO, thickness, height, material IDs, gutter dilation, and `GeometryMasks`), UV tiling for atlases above 1024 (`BakeQualityOptions::tile_size`), and MikkTSpace-style vertex tangents (`compute_vertex_tangents`).
- **`detail_maps`**: When `BakeStageSpec::export_detail_maps` is set, embeds named AO, cavity, curvature, height, displacement, and sculpt-normal PNGs in the GLB under `materials[0].extras.rndr_bake_maps`. Cavity is `(0.5 - curvature) * 2` clamped to `[0, 1]`. Materials can sample those texture indices; the viewport uses the height map for asset parallax.
- **`bundle`**: Forsyth linear-speed vertex-cache optimization (`optimize_vertex_cache`, `compute_acmr`), automatic convex-hull and top-down compound-box physics collision proxies (`CollisionProxy`, `build_convex_hull_proxy`, `build_compound_box_proxy`), and multi-LOD `StreamingAssetBundle` descriptors with `PbrSurfaceHints`.
- **`material_stack`**: Substance-style serializable `MaterialStack` with `SmartMask`s (`ChamferWear`, `ChippedPaint`, `RecessGrime`, `TopDust`, `SubsurfaceThin`, `TriplanarNoise`, `FabricWeave`, `Decal`, `HeightBand`, combinators), `CustomMaskBitmap` overrides, and production recipes (`worn_robot_armor`, `organic_creature_hide`, `tactical_woven_cloth`) compiling directly into `rndr_motion::MaterialGraph`.
- **`creature`**: Arbitrary `SkeletonTemplate`s (`quadruped`, `winged_dragon`, `serpentine`, `asymmetric_mech`, plus `add_limb`), modular procedural `AnatomyKind` attachments (`CurvedHorn`, `FangTooth`, `Claw`, `TailSpike`, `ArmorPlate`, `WingMembrane`), automatic distance skinning, pose-space corrective joint shapes (`CorrectiveShapeSpec`), advanced glTF PBR extensions (`rndr_character::PbrExtensions`), and deterministic PBD `ClothSimulator` compiling into `rndr_character::Character` / `.glb`.
- **`recipe`**: Deterministic 64-bit FNV-1a Merkle-hashed 7-stage `AssetRecipe` DAG (`SourceGeometry` including `GeometrySource::Multires` → `RetopoAndUv` → `HighToLowBake` → `MaterialCook` → `RigAndCorrectives` → `SkinAwareLods` → `GlbPackage`), `PipelineCache`, `AssetPipeline`, `FullPipelineExecutor`, and `CompiledAsset::to_streaming_bundle`.

### Companions Upgraded in `rndr_character` & `rndr_motion`
- `rndr_character`: Explicit `TANGENT` (`VEC4`) glTF attribute export and `PbrExtensions` (`KHR_materials_clearcoat`, `KHR_materials_sheen`, `KHR_materials_anisotropy`, `extras.rndr_subsurface`) round-trip read/write.
- `rndr_motion`: `PbrMaterial` parsing for `KHR_materials_clearcoat`, `KHR_materials_sheen`, `KHR_materials_anisotropy`, and `extras.rndr_subsurface`; `SculptMesh` surface BVH + sparse delta undo + brush alphas + multires displacement layers; `SkinnedLodChain`; geometry-aware `MaterialGraph`.

## Verification

```bash
cargo test -p rndr_pipeline
cargo clippy -p rndr_pipeline --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc -p rndr_pipeline --no-deps --all-features
python3 scripts/design-lint.py
```
