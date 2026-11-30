> Historical Sound-only pilot record. Shared renderer implementation, all-widget
> rollout and continuity are now documented in [README.md](README.md) and
> [SHARED_MATERIAL_EVIDENCE.md](SHARED_MATERIAL_EVIDENCE.md). Status below is historical.

# Sound optical material pilot

## Purpose and boundaries

Bridge the lab optics into **one existing Sound slider**, not define the final
material design limit. Appearance should emerge from geometry, material,
lighting and state. Apple imagery remains a readability/visual reference, not
an instruction to paint highlights. Settings layout, live article text, shared
capture, Clear/Tinted, separate foreground and the other three widgets remain.
No public API, new dependencies, dispersion, caustics, redesign or conversion of
those remaining widgets is introduced. This is an example-private proof.

## Run and compare in place

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo run -p rndr --example glass_settings --no-default-features \
  --features parley,accesskit
```

- **F6**: Original ↔ Optical, same Sound position, controls, content and state.
- **F7**: normal dielectric index 1.5 ↔ index-matched 1.0 (surrounding medium 1.0).
- **F8**: all glass off/on, without changing captions or control state.
- Scroll the exposed article margin at x=65: real shaped text moves behind it.
- Light/Dark/Auto, accent, Clear/Tinted and every original widget still work.

CLI initial states: `--original`, `--index-matched`, `--neutral-interface`.
The last is a separate bypass of both interfaces, retaining blur/tint/coverage:
it is **not** equivalent to `--no-effect`. Equal indices should equal this
bypass, not magically remove the slider's non-interface material.
`--page-offset -20.25 --article-offset -178.25` exercises fractional placement
in native windows and exports. Offsets must be finite and nonpositive.
`--capture PATH` exports via the native GPU renderer; `--scale-1` selects 1×,
otherwise exports are 2×. These are **offscreen exports**, not a claim of a 2×
native display. F keys may require Fn depending on keyboard configuration.
`RNDR_SETTINGS_PROBE=1` logs mode, glass-off state and all existing state probes.

## What is shared, exactly

`examples/optical_interface.wgsl` contains the **unchanged** implementations moved
from:

1. `optics_lab/lens.wgsl`: `snell(d,n,eta)`, with explicit discriminant and invalid
   incident / total-internal-reflection handling.
2. `optics_lab/glass.wgsl`: `Split` and `split(d,n,n1,n2)`, the exact lossless,
   unpolarized dielectric Fresnel equations, reflected/transmitted directions,
   equal-index identity and TIR classification. This is not Schlick or a rim mask.

Lens, Glass Bench and Settings concatenate that same file before their shader.
Lens and Bench retain their original geometry, sampling and ray policies.
Their full deterministic and GPU suites are exercised after extraction. The
boundary GPU fixture's extraction endpoint changes from the moved `struct Split`
to the immediately following `fn irradiance`; its hit kernel is unchanged.
The two shared functions retain their historical valid-input policies rather
than silently changing either lab consumer during the extraction.

Settings uses Lens's curved-entry / planar-exit / finite-receiver construction:
orthographic eye +z, entrance normal from shape derivative, refraction into glass,
intersection with planar bottom, refraction back into air, then intersection with
a backdrop receiver. Coordinates, height, receiver distance and silhouette
coverage are in **device pixels** during tracing; the resulting sample converts
back to logical coordinates for the existing shared separable blur.

The pure `bevel.wgsl` production kernel is also invoked directly by an actual
GPU compute test. At 2pt inside the bevel, normal IOR gives 3.7535839px bend
and 0.0798173 total interface reflection at 1× (7.5071678px at 2×); equal
indices give exactly zero bend/reflection and unit transmission. The planar
center has zero bend at either index (normal reflection 0.0784).

The Fresnel functions weight transmission by `(1-Rfront)*(1-Rexit)` and reflection
by the remaining power. Reflected direction indexes a declared broad studio sky
(dark floor to cool overhead light), not a painted white border. There is no
spatial rim mask on Sound. Clear/Tinted retains its original blur and tint policy.

## Shape and antialiasing

`gpu.rs` separates example-private `BevelShape` (width 8pt, rise 3pt, base 1pt)
from `OpticalMaterial` (IOR 1.5, receiver gap 12pt, environment exposure 1).
`GlassSurface` continues to own the mounted rounded rectangle/radius. These are
internal inputs, **not** a proposed stable API. Defaults convert together using
`site.scale` before shading.

Let `d` be rounded-rectangle signed distance, negative inside; `g=∇d` its analytic
outward gradient. With width `w`, rise `a`, base `b`:

```text
t = clamp(-d/w, 0, 1)
h = b + a (2t - t²), entrance z = -h
outward slope = 2a/w (1-t)
normal = normalize((g * outward_slope, -1))
coverage = clamp(0.5 - d_device, 0, 1)
```

The SAME rounded SDF selects coverage and the height derivative: no independent
rim offsets or normals painted on top. The height derivative reaches zero at the
inner bevel boundary, so the center is planar and has zero lateral displacement.
The silhouette uses an approximately one-physical-pixel reconstruction footprint,
not one logical point at every scale. Output is premultiplied and blended against
the untouched destination. Opaque original surfaces still write alpha=1, preserving
their path exactly. Foreground labels/glyphs/knobs/focus paint afterward as before.

### Explicit approximations

- A shallow 2.5D height field over a rounded footprint with a planar bottom; not
  exact curved closed-solid intersection or a vertical sidewall trace. The outer
  footprint clips the surface; the bevel's terminal sidewall is not simulated.
- One through path. Secondary reflection power is assigned to the environment
  using the entrance reflected direction. We do not trace the exit-reflected
  path, recursive internal bounces, absorptive path length or a caustic receiver.
- The broad analytic studio environment is deliberately quiet, not the Bench's
  finite lamp/window scene. Fresnel **math** is shared, not all its lighting.
- Existing separable Gaussian blur and tint remain a UI readability policy, not
  a derived microfacet scattering/absorption simulation. Blurred receiver sampling
  is not an exact physical radiance integral. The scene backdrop is a 2D receiver.
- One-pixel distance coverage approximates reconstruction, not exact area
  integration/MSAA of the optical solid. No temporal accumulation is used.
- Existing full-target capture/scratch allocation and Gaussian taps are unchanged;
  this pilot does not establish multi-widget performance or a production budget.

## Foreground text investigation

The baseline already fixed rescaled nearest-sampled glyphs in `rndr_render` and
set a 12pt caption floor. This pilot does **not** modify text sampling or typography.
The same actual Sound percentage, focus detail and player subtitle are compared
with glass off/on, light/dark, 1×/2× GPU render scales, at page/article fractions
0, .25, .5, .75. Independently rendered foreground coverage is alpha-composited
against each material-only frame: **104,704 caption samples pass within four
channel values**. The existing foreground/capture-order test also passes.

No additional glass-induced foreground resampling/compositing corruption was
reproduced by these checks. This does **not** prove that the original unmodified
coverage is aesthetically ideal, or reproduce the human's unspecified text,
monitor and motion conditions. Actual native 1× on/off captures are provided.
Only a 1× macOS screen was attached; a native 2× window was not validated. Image
inspection tools returned artifact metadata in this agent host, not usable
pixel attachments for a reliable subjective review. Consequently clean-looking
captions/no visible shimmer are **not** claimed from model visual inspection.
No speculative global glyph-filter change is warranted by the current evidence.

## Verification and evidence

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo test -p rndr --example glass_settings --no-default-features --features parley,accesskit
cargo test -p rndr --example glass_settings --no-default-features
cargo test -p rndr --example glass_settings --no-default-features --features parley,accesskit \
  -- --ignored --nocapture
cargo test -p rndr --example optics_lab --no-default-features --features parley,accesskit
cargo test -p rndr --example optics_lab --no-default-features --features parley,accesskit \
  -- --ignored --nocapture
cargo test -p rndr --example glass_segmented --no-default-features --features parley,accesskit
cargo test -p rndr_render --no-default-features --features parley --lib
cargo clippy -p rndr --example glass_settings --example optics_lab \
  --no-default-features --features parley,accesskit -- -D warnings
cargo fmt --all --check
git diff --check
```

Recorded outcomes (macOS / Apple M4 / Metal):

- **9 deterministic Settings tests** pass with Parley/AccessKit and feature-off:
  original state/input/accessibility/gesture ownership and preservation tests,
  plus proof-key state preservation and bevel finite-difference/coverage math.
- **5 Settings GPU tests**: original capture-order/glyph test, new index-match A/B
  matrix, moving coverage, identical captions and direct production-kernel readback. GPU absence is a failure, not skip.
- Matched vs independent interface bypass: **28,576,000 byte-identical pixels**.
  The matched Sound interior still differs from glass-off (blur/tint retained).
  Original vs optical: **27,388,000 pixels outside Sound unchanged**.
  Normal vs matched: **1,106,837 Sound pixels differ** over the matrix.
- **68,672 contour pixels** agree with independently evaluated analytic coverage
  through 16 subpixel phases at 1×/2×, including **6,336 partial-coverage pixels**.
  Tests bound compositing error; they are not a subjective shimmer certification.
- Original GPU test: **11,121,920 outside-effect pixels** unchanged,
  **14,008 independent foreground samples** pass. Static fractional repeat exact.
- Optics Lab **41 deterministic + 4 GPU tests**, preserved segmented **4
  deterministic tests**, renderer **94 library tests**, strict targeted Clippy,
  formatting and diff checks pass. Existing manifest warnings remain.

Native macOS 1× window input/probe logs verify F6/F7/F8, Sound pointer/keyboard
(Home=0, End=100, Left=99), clamping, exposed article wheel, light/dark, toggle,
player skip/play/pause, notification dismiss/trigger and Tab/Shift-Tab. Paused
update counts remained 87→87 over 3s normally and 89→89 with reduced motion. Native
pixel comparisons isolate A/B changes to Sound after matching keyboard modality
(27,779 dark / 27,833 light changed pixels, both bounding boxes exactly the
Sound footprint in the window capture);
changing from pointer to keyboard can legitimately add a focus cue elsewhere.
Native AccessKit numeric actions are covered deterministically, not certified
with an actual screen reader. OS preference switching, touch/pen/IME, other
platforms and native 2× are untested. No toolkit API, dependency or renderer mutation was needed.

Ignored evidence under `local-captures/optical-slider/` includes:

- `native-dark-glass-on.png`, `native-dark-original.png`,
  `native-dark-index-matched.png`, `native-dark-glass-off.png`
- `native-light-optical.png`, `native-light-original.png`,
  `native-light-index-matched.png`, `native-light-glass-off.png`
- `native-dark.log`, `native-actions.log`, `native-light-corrected-actions.log`,
  `native-pixels.log`, `native-light-pixels.log`, `native-idle.log`,
  `native-final.log`, `native-final-actions.log`, `native-final-tinted-accent.png`
- `{dark,light}-{Original,Optical,IndexMatched,NeutralInterface}-{1,2}x-{0,0.25,0.5,0.75}.png`
  and corresponding glass-off exports; these use the native renderer offscreen.
- `unit.log`, `no-feature-unit.log`, `gpu.log`, `optical-gpu.log`,
  `coverage-gpu.log`, `caption-gpu.log`, `transport-gpu.log`, `lab-unit.log`, `lab-gpu.log`,
  `segmented.log`, `renderer.log`, `clippy.log`, `final-settings-all.log`
  (14/14 passed in one invocation) and manifest.

Captures/logs are not committed. The local manifest binds the exact final commit,
source hashes and evidence hashes. Nothing is pushed or merged.

## Recommendation and downstream handoff

The automated optical proof works and is suitable for **owner review**, not
immediate conversion of every widget or a public material API. Inspect the native
A/B and moving text on the human's display, especially the reported captions,
then trial the same bounded surface model on another silhouette. Retain A/B,
index-match, independent foreground and analytic subpixel tests as rollout gates.

Reusable seam: `BevelShape` + `OpticalMaterial` in `gpu.rs`, shared dielectric
functions in `optical_interface.wgsl`, shape-derived SDF/coverage in `glass.wgsl` and pure height/normal/
receiver transport in `bevel.wgsl`, mounted `GlassSurface` geometry in
`widgets.rs`. Shader inputs must stay physical-pixel coherent and foreground must
remain outside capture. The current shape/material uniforms are shared by the
one proof surface; a per-surface opt-in/material binding is needed for additional
widgets. The current four-surface nearest-SDF loop is **not** a smooth union,
grouping/material continuity solution or general shape generator.

Missing for the original broader material goals: geometry/profile generator and
stable validation rules, per-surface material/preset declarations, consistent
lighting inputs, nonplanar exits/finite sidewalls and absorption, group topology
and smooth continuity, dynamic deformation/energy/state coupling, tested
roughness/scattering transport, and measured allocation/shading budgets. Existing
player transport stays a local simulated control, unrelated to optical energy.
This pilot adds no dynamics, springs, interaction-energy transport, preset system,
water/acrylic/crystal implementation or general public surface/material contract.
Those need their own geometry/transport invariants and cross-widget input,
pixel/CPU-GPU, index-match, motion, idle and accessibility regression coverage;
copying this shader into each widget is not the recommended next step.
