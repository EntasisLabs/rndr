# `rndr_pipeline_ui`

Interactive Material Node Editor, Live PBR Shaderball Preview, and end-to-end headless Vulkan 3D production showcases (**The Creature** & **The Robot**) for `rndr_pipeline`.

## Features

- **Material Node Graph Editor & Layer Stack**: Visualizes every `rndr_pipeline::MaterialStack` compiled down to `rndr_motion::MaterialGraph` nodes and typed Bezier wires, with interactive layer toggles, opacity/blend controls, preset switching (`Worn Robot Armor`, `Organic Creature Hide`, `Tactical Woven Cloth`), and smart-mask parameter inspection.
- **Live Physically-Based Shaderball Preview**: Evaluates procedural `SmartMask`s against an analytical chamfered/ribbed studio shaderball (`Curvature`, `AmbientOcclusion`, `WorldNormal`, `WorldPosition`, `Thickness`) and renders live GGX PBR lighting plus individual channel inspection (`Lit`, `Albedo`, `Metallic`, `Roughness`, `Curvature`, `AO`, `Normal`, `Height`).
- **Headless Vulkan 3D Production Showcases**:
  - `creature_showcase`: Compiles a horned, winged SDF creature + draped cloth cape end-to-end through `rndr_pipeline` into a textured `.glb` and captures multi-angle 1280×720 Vulkan beauty shots, diagnostic passes, and baked PBR channel contact sheets.
  - `robot_showcase`: Compiles an asymmetric chamfer-worn kitbash/CAD mech end-to-end through `rndr_pipeline` into a textured `.glb` and captures multi-angle 1280×720 Vulkan beauty shots, chamfer-wear close-ups, diagnostic passes, and baked PBR channel contact sheets.

## Usage

```bash
# Headless Material Studio UI snapshot
cargo run -p rndr_pipeline_ui --features export -- --snap out/material_studio.png --preset robot

# End-to-end Creature 3D Vulkan showcase
cargo run -p rndr_pipeline_ui --features export --example creature_showcase -- --out out/creature

# End-to-end Robot 3D Vulkan showcase
cargo run -p rndr_pipeline_ui --features export --example robot_showcase -- --out out/robot
```
