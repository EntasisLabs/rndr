# `rndr_pipeline_ui`

Interactive Material Node Editor, Live 3D Vulkan Finish-Review Workstation, PBR Shaderball Preview, and end-to-end headless Vulkan 3D production showcases for `rndr_pipeline`.

## Features

- **Live 3D Finish-Review Workstation (`--mode finish-review`)**: Embeds a real `rndr_motion::Viewport` alongside a Scene Collection outliner, Finish Layers stack with global `Patina strength` (`0%` Base Finish ↔ `65%+` Aged Finish) hot-swap, bottom 5-node Shader Editor chain, 4 baked UV channel maps, and Finish Inspection Console.
- **Material Node Graph Studio (`--mode studio`)**: Visualizes every `rndr_pipeline::MaterialStack` compiled down to `rndr_motion::MaterialGraph` nodes and typed Bezier wires, with Substance-style layer toggles, opacity/blend controls, preset switching (`AXLE_07 Cobalt Armor`, `Ossified Brute Flesh`, `Worn Robot Armor`, `Organic Creature Hide`, `Tactical Woven Cloth`), and a live GGX PBR Shaderball preview across 8 inspection channels.
- **Headless Vulkan 3D Production Showcases**:
  - `axle_mech_studio`: Compiles the faceted cobalt-and-graphite `AXLE_07` mech (`512×512` BVH ray bake, dual Base 0% vs Aged 65% finish cooks, 21-bone rig, split-screen patina render).
  - `ossified_brute_showcase`: Compiles an asymmetric dark-fantasy ossified brute boss (high-density SDF + multires muscle/scar displacement, `512×512` ray bake, world-pos charred shoulder rot, custom 37-bone asymmetric rig with skeletal bone arm + skull belt + warhammer + 50-frame PBD tattered loincloth).
  - `creature_showcase`: Compiles a horned winged volcanic wyvern + draped PBD cloth mantle.
  - `robot_showcase`: Compiles the "Vanguard Mk-IV" asymmetric combat mech with chamfer wear and recess grime.

## Usage

```bash
# Live 3D Finish-Review Studio snapshot (Aged 65% vs Base 0%)
cargo run --release -p rndr_pipeline_ui --features export -- --mode finish-review --preset axle --patina 65 --snap out/finish_review_aged.png
cargo run --release -p rndr_pipeline_ui --features export -- --mode finish-review --preset axle --patina 0 --snap out/finish_review_base.png

# Classic Material Node Graph + Shaderball Studio snapshot
cargo run --release -p rndr_pipeline_ui --features export -- --mode studio --preset robot --snap out/material_studio.png

# Wave 4 Look-Dev Showcases
cargo run --release -p rndr_pipeline_ui --features export --example axle_mech_studio -- --out out/axle07
cargo run --release -p rndr_pipeline_ui --features export --example ossified_brute_showcase -- --out out/brute
```
