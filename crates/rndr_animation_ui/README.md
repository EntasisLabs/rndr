# `rndr_animation_ui` — Interactive Anime Cutscene Studio

A dark-studio, Toon Boom / After Effects / Blender VSE–inspired cutscene authoring and preview workspace built on [`rndr_animation`](../rndr_animation), [`rndr_core`](../rndr_core), and [`rndr_paint`](../rndr_paint).

100% headless-testable via `rndr_core::Sim` + `rndr_paint::frame`, and renderable to either a live native desktop window or a crisp offscreen PNG snapshot (`--snap`).

## Workspace Layout

- **Top Header Bar (`44px`)** — Studio brand badge, cutscene title, live `24fps` SMPTE timecode readout, active shot badge, and status pill.
- **Main Cutscene Viewport** — Framed `AnimationStage` (`SurfaceSlot`, plus live WGSL post-FX & procedural VFX via `AnimationGpuPlugin` when the `gpu` feature is enabled).
- **Right Inspector Panel (`284px`)** — Shot telemetry (shot name, local frame, camera motion/zoom/roll, hit-stop indicator, active subtitle), **Animator Overlays** (`Onion Skin`, `Skeleton IK`, `Reduced Motion`, `Loop`), live **GPU Post-FX Look** switcher (`Track`, `Clean`, `Cinema`, `Sakuga`, `Shockwave`, `Halftone`), recent `FiredCue` monitor, and export triggers.
- **Bottom Transport & Multi-Track X-Sheet Dock (`228px`)** — Transport controls (`|<<`, `< -1F`, `Play/Pause`, `+1F >`, `0.25x..2.00x`, `Loop`, shot quick-jump tabs) above a custom vector `TimelinePainter` showing:
  1. **SMPTE Ruler (`24fps`)** with major/minor frame ticks and playhead diamond.
  2. **Shots & Cadence** lane with color-coded shot blocks and transition badges (`FADE`, `WHIP`, `SLASH`, `FLASH`, `IRIS`).
  3. **Hit-Stop & Sakuga FX** lane with amber hit-stop freeze bars, crimson/white impact ticks, cyan slash/smear/speedline spans, and violet GPU FX spans & keyframe diamonds.
  4. **Subtitles & Dialogue** lane with speaker + caption bars.
  5. **Audio & Event Cues** lane with channel-coded diamond markers (`Bgm`, `Sfx`, `Voice`, `Ambience`, `Event`).

## Running the Studio

Launch the interactive desktop workstation with the built-in 3-shot, 72-frame anime demo (`"Astral Eclipse — Studio Demo"`):

```sh
# Headless-safe default build (CPU vector cel/rig rendering)
cargo run -p rndr_animation_ui

# With live WGSL anime post-FX & procedural VFX shaders
cargo run -p rndr_animation_ui --features gpu

# Render an offscreen 1440x900 PNG screenshot at frame 38 (with onion-skin + skeleton IK)
cargo run -p rndr_animation_ui --features export -- --snap out/studio_f38.png

# Custom frame, resolution, or Post-FX preset
cargo run -p rndr_animation_ui --features export -- --snap out/studio_halftone.png \
    --width 1280 --height 800 --frame 38 --preset halftone
```

## Keyboard Shortcuts

| Key | Action |
| --- | --- |
| `Space` | Play / Pause |
| `Left` / `Right` | Step `-1` / `+1` frame (pauses playback) |
| `Shift+Left` / `Shift+Right` | Jump to previous / next shot |
| `1`–`9` | Jump directly to shot `1..9` |
| `O` | Toggle Animator Onion Skin ghosts |
| `K` | Toggle Skeleton & IK debug overlay |
| `M` | Toggle Reduced Motion accessibility mode |
| `L` | Toggle timeline looping |
| `R` | Restart from frame `0` |
| `P` | Cycle GPU Post-FX Look preset |

## Embedding in a Custom App

```rust
use std::sync::Arc;
use rndr_animation_ui::{build_demo_cutscene, spawn_studio, StudioPlugin};
use rndr_core::{Sim, Viewport};
use rndr_paint::frame;

let mut sim = Sim::new();
sim.world().insert_resource(Viewport::new(1440.0, 900.0));
sim.app.add_plugin(StudioPlugin);
let _entities = spawn_studio(sim.world(), Arc::new(build_demo_cutscene()));

let painted = frame(&mut sim.app);
assert!(!painted.quads.is_empty());
assert!(!painted.draws.is_empty());
```

## Features

- `default` — Headless studio UI, timeline painter, and CPU vector stage playback.
- `gpu` — Enables `rndr_animation/gpu` (`AnimationGpuPlugin`) for live WGSL post-FX & VFX passes inside the viewport.
- `export` — Enables `gpu`, `rndr_animation/export`, `rndr_render/capture`, and `rndr_render/parley` for `--snap <out.png>` offscreen studio rendering.
