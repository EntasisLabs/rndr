# Settings + shared optical material

The accepted Sound pilot (`805375611f3444402316edbd7507a71758a07fbd`)
is now promoted to **one reusable renderer implementation for every participant**:
slider, toggle, compact player and notification. The specialized Optics Lab / Prism
tracers remain diagnostic references, unchanged. Apple references inform quiet
centers, rounded optical edges and crisp independent foreground—not a clone.

## Run

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo run --offline -p rndr --example glass_settings --no-default-features --features parley,accesskit
cargo run --offline -p rndr --example optical_material_lab --no-default-features --features parley,accesskit
```

Settings opens at 760×880 logical points on a 760×940 scrollable page. Dark/light/
auto, accents, clear/tinted tuning, Sound's pointer/keyboard/numeric accessibility,
Focus toggle, local demo playback/scrub/skip and notification dismissal remain
application-owned. Tab/Shift-Tab focus native controls; arrow/Page/Home/End numeric
keys retain native meaning. Pointer capture does not become article scrolling.
Play advances a **local clock**, not audio; notices are not OS notifications.
Article scrolling changes the live backdrop independently of the glass.

Settings diagnostics (same UI/state, no control reconstruction):

| Key | Action |
| --- | --- |
| F6 | baseline blur/artistic treatment ↔ shared optical transport |
| F7 | matched IOR ↔ optical |
| F8 | all effects off/on (off also removes backdrop capture) |
| F9 | glass ↔ frosted warm acrylic, through the same pipeline |
| F10 | move the shared directional light |
| F11 | opaque reduced-transparency fallback |

CLI flags: `--light`, `--clear`, `--tinted`, `--reduced-motion`, `--acrylic`,
`--opaque` (alias `--reduced-transparency`), `--scrolled`, `--original`,
`--index-matched`, `--neutral-interface`, `--no-effect`, `--no-foreground`,
`--page-offset -0.25`, `--article-offset -178.25`, `--capture PATH`,
`--scale-1` (export default is 2×). `RNDR_SETTINGS_PROBE=1` logs update state.

## Continuity Lab

Two independent native buttons **move together and separate**, while the optical
pass composes their rounded SDFs with a compact smooth minimum (24pt support).
Normals and transport derive from the final field, not the winning participant.
The connected interior has no hidden join rim. Geometry offsets drive native
layout and material together; each node keeps its own label, hit ownership,
focus and accessibility name. Overlap follows ordinary native paint/hit order;
the optical bridge does not invent a third input target.

F2 joins/separates; F3 reduced motion; F4 moves light; F5 glass/acrylic;
F6 baseline/optical; F7 matched; F8 off; F9 opaque. Click or Tab then Enter/Space
activates each participant and starts a bounded critically damped material pulse.
The pulse deforms entrance rise by at most 12%, settles exactly at one second,
and never schedules itself. Join motion is a bounded 0.6-second eased transition.
Reduced motion (local OR system) snaps motion and suppresses pulses.

```sh
cargo run --offline -p rndr --example optical_material_lab --no-default-features \
  --features parley,accesskit -- --joined --reduced-motion \
  --capture local-captures/shared-material/lab-joined-2x.png
```

`RNDR_LAB_PROBE=1` logs transition, individual selections, scheduling and actual
material allocation/encode counters on updates. Idle means **no new updates**,
not merely a false `effects_animating` query. Native probes are opt-in.

## Reuse and ownership

- **`rndr_core::optical_material` is GPU-free:** validated `RoundedGeometry`,
  `Profile`, `OpticalMaterial`, `LightEnvironment`, compact `smooth_union`, and
  caller-driven `MaterialPulse`. Material owns no layout, input or frame requests.
- **`rndr::OpticalMaterialEffect`** (from `rndr_render`) implements `GpuEffect`.
  Construct with up to 16 rounded participants in slot-local logical coordinates.
  Set its `SharedOpticalScene` to an application-owned `Arc<Mutex<OpticalScene>>`.
  One immutable snapshot per draw carries material, shared lighting, bounded
  translations, visibility, group support, pulse and opaque fallback.
- Slot data is `[body_strength, dark_appearance, reserved, diagnostic_mode]`.
  Modes: negative disabled, 0 baseline, 1 optics, 2 matched, 3 independent interface
  bypass. `visible` is generic participant visibility, not a hardcoded widget ID.
- Place labels/controls/focus **under the EffectSlot entity**, so the normal paint
  walk draws them after optics. Keep native hit/focus/a11y nodes independent.
- `components.rs` remains example-level widget composition: configurable metadata,
  native mounting and foreground painting. There is no copied shader per widget.
  `widgets::GlassSurface` is an alias of core `RoundedGeometry`, not a second model.

```rust
let geometry = rndr_core::optical_material::RoundedGeometry::new(20.,30.,268.,108.,22.);
let scene: rndr::SharedOpticalScene = Default::default();
scene.lock().unwrap().material = rndr_core::optical_material::OpticalMaterial::acrylic();
let mut effect = rndr::OpticalMaterialEffect::new(vec![geometry]);
effect.state = scene.clone();
let mut effects = rndr::GpuEffects::new();
effects.insert(1, effect); // app installs effects in World
// EffectSlot::new(1).with_backdrop().with_data([0.55,0.,0.,1.])
// App owns placement, independent control nodes and redraw scheduling.
```

## Optical model and bounds

The rounded SDF gives subpixel device coverage. Its composed gradient and a
parabolic entrance profile give a normalized 3D entrance normal; the exit is a
planar interface. Shared Snell/Fresnel transport derives bend, reflection and
internal path length. Beer–Lambert `exp(-absorption * path_length)` operates on
linear-light RGB after filtered backdrop sampling. Zero absorption is identity;
matched indices give exactly zero interface reflection and lateral bend, while
independent body/blur/coverage remain. Internal TIR is finite and terminates
transmission; it is not an iterative multi-bounce path tracer.

Profile width/rise/base thickness, elevation, IOR, absorption, roughness and a
movable shared directional light are declarative Rust values. Roughness widens
both filtering and the source response; acrylic is not a separate shader. Live
luminance adapts the quiet body for the independent dark/light foreground. Opaque
fallback is invariant to transport/lighting and needs no missing OS transparency
API. System reduced motion is supported; reduced transparency is explicit.

Validated ranges: IOR 1–2.5; profile width 0.25–64pt, rise/base thickness 0–32pt;
elevation 0–64pt; absorption/roughness/pulse 0–1; group support 0–32pt; translations
±2048pt. Sampling displacement is clamped to ±64pt/axis, path length to 128pt,
source coordinates to pixel centers inside the target. Gaussian support is 20pt
per axis. Blur scissor padding is derived conservatively from **filter support +
maximum displacement + subpixel coverage + group support**, not the old 24pt.
The smooth union is an explicit bounded ordered fold (up to 16 participants),
not associative topology, a fluid engine, finite sidewalls or general 3D tracing.

## Capture order and cost

The existing renderer capture mechanism is **unchanged**: exactly one shared
backdrop slot in Settings, then material, then independent foreground. Do not
multiply full-frame copies per widget or reuse a snapshot across paint barriers.
No-effect now clears `backdrop` while preserving intentional playback scheduling.

One full-target RGBA16F horizontal-filter texture, one uniform buffer and
format/sample-count pipelines are retained/reused. Two bind groups and the
renderer capture/staging resources are still encoded per draw. The scratch is
8 bytes/physical pixel; full-target storage remains even when scissored shading
is small. `OpticalResourceStats` counts actual effect draws, texture creates/reuse,
uniform/pipeline creates and horizontal scissor pixels. It does **not** claim
renderer copy counters, exact bandwidth or GPU time.

```sh
cargo run --offline -p rndr --example glass_settings --no-default-features \
  --features parley,accesskit -- --benchmark
```

The benchmark uses `Exporter::submit_frame` with a reused target and **no pixel
readback**: 60 warmup + 240 CPU encode/submit samples, 0/1/4/16 participants,
sparse/clustered coverage, 1×/2×. Queue completion is drained outside timed
samples in bounded batches; driver backpressure can still enter CPU durations.
It reports clearly **derived** copies/bytes from shown slot count and target size,
actual effect resource counters, p50/p95 CPU time, adapter and no-readback status.
It is not native presentation, GPU timestamp certification or a bandwidth test.
`Exporter::render_frame` remains the separate pixel-acceptance/readback path.

See [SHARED_MATERIAL_EVIDENCE.md](SHARED_MATERIAL_EVIDENCE.md) for exact checks,
results, native evidence and limits. [OPTICAL_PROOF.md](OPTICAL_PROOF.md) records
the historical Sound-only pilot; its scope/status is superseded by this delivery.
