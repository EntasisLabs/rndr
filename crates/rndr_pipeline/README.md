# `rndr_pipeline`

Headless 3D asset production pipeline for `rndr` — bridging organic high-density sculpting, production hard-surface modeling, geometry-aware PBR materials, high-to-low baking, and creature rigging into game-ready `.glb` assets.

## Architecture (Wave 1)

- **`sdf_sculpt`**: Sparse chunked voxel SDF remeshing (analytic primitives + smooth CSG unions/subtractions for organic body/horn/limb merges), surface extraction with analytic SDF normals, multiresolution displacement layers, and brush alpha stamps.
- **`poly_edit`**: Production half-edge mesh topology (`HalfEdgeMesh`) with edge loops/rings, inset, extrude, bridge, weld, per-edge bevel weights, UV seams, hard/weighted normals, non-destructive `ModifierStack`, kitbash hierarchy/pivots, and `rndr_motion::Form` / `Design` CAD bridging.

Companions upgraded in `rndr_motion`:
- `SculptMesh`: surface BVH localized brush queries/re-normals, sparse per-vertex delta undo/redo, brush alphas, and multiresolution displacement layers.
- `LodChain`: skin-aware, morph-target-preserving, material-slot-preserving QEM simplification (`SkinnedLodChain`).
- `MaterialGraph`: geometry-aware `GeometryMasks` (`Curvature`, `AmbientOcclusion`, `WorldPosition`, `WorldNormal`, `Thickness`), `Triplanar`, `LayerBlend`, and `Decal` nodes.

## Verification

```bash
cargo test -p rndr_pipeline
cargo clippy -p rndr_pipeline --all-targets -- -D warnings
python3 scripts/design-lint.py
```
