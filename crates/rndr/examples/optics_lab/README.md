# Finite solid Prism / 2.5D upgrade

**[Finite white-beam prism: model, controls, exact commands and evidence → PRISM.md](PRISM.md)**

Prism (the default tab / `1`) now integrates a finite white beam through the
actual finite 3D triangular solid (including end caps) into a continuous spectrum
on a real two-axis screen. Drag X/Y to yaw/pitch the prism with a fixed camera.
`D` removes material dispersion without removing glass bending. Other modes are
preserved. The notes below remain historical context for their milestones.

---

# Optics Lab v4: Glass Bench + the three prior modes

**[Glass Bench guide, demo sequence, model and verification → GLASS_BENCH.md](GLASS_BENCH.md)**

Run the new mode with `--glass`, press `4`, or click **4 Glass Bench**. It brings
Fresnel environment reflections, bounded internal paths/TIR, a shared draggable
finite lamp, forward receiver caustics, deformation and genuine two-body union
coalescence together. All changes remain example-local. The first three modes
are preserved; the v3/v2 notes below remain their historical reference.

---

# Optics lab v3: Prism / Interface Bench / Live Lens

The third experiment bends **the actual current RNDR backdrop pixels**, not an
analytical ray drawing, duplicated checkerboard, blur, static texture, or UV
ripple. Prism and Interface Bench, their transport code and export flags remain
intact. All additions are example-local: **no renderer hook, public material API,
new dependency, crate, or compositor redesign**.

## Run the native demo

```sh
# Same debug profile throughout; keep disk use low. No release or workspace build.
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo run -p rndr --example optics_lab --no-default-features --features parley -- --lens
```

Click **1 Prism / 2 Interface Bench / 3 Lens**, or press `1` / `2` / `3`.
State is preserved across modes. Lens controls:

- Drag **inside the circular lens**; it follows pointer displacement without a
  press snap and stays within the checkerboard panel.
- Scroll the text with the wheel/trackpad; `J` / `K` provide deterministic ±60 pt
  steps. The lens does not move. `C` changes the actual text's revision number.
- `I` or the **Glass / Matched** button toggles n=1.50 / n=1.00.
- `R` or **Reset** restores lens position, glass, content and scroll.
- The foreground label and outline are painted **after** the refracted image.

On this host a newly launched native window stayed blank until its first input;
activate it and press `3` as part of reproduction. Both native runs reproduced
this startup/wake issue, not a backdrop-sampling failure. We did not change the
native runner to conceal it. The deterministic exports do not need this wake.
The scene is the existing fixed 1100×740 pt lab, not responsive UI; smaller windows
clip it. Native interactions below used the full-size window.

```sh
mkdir -p local-captures/optics-v3
target/debug/examples/optics_lab --png local-captures/optics-v3/glass.png --lens
target/debug/examples/optics_lab --png local-captures/optics-v3/scroll.png --lens --scroll 72
target/debug/examples/optics_lab --png local-captures/optics-v3/matched.png --lens --matched
# Earlier exports continue to work:
target/debug/examples/optics_lab --png local-captures/optics-v3/prism.png --normals
target/debug/examples/optics_lab --png local-captures/optics-v3/bench.png --bench --incidence 35
```

## What is sampled and in what order

1. One RNDR `CanvasPainter` paints the checkerboard and current scrolled text.
   Its panel scissor uses the existing RNDR layer machinery.
2. A child `EffectSlot::with_backdrop()` obtains **one copy of the already painted
   current target** using the existing GPU effect facility. `GpuEffect::draw`
   binds `EffectContext::backdrop()`, never a CPU-generated replacement texture.
3. The example-local WGSL traces a reciprocal viewing ray through two analytical
   interfaces, then loads that exact backdrop pixel. Pixels outside the aperture
   are discarded and leave the original content alone. Sampling is nearest texel
   (`textureLoad`), deliberately no blur; magnified text can show pixel steps.
4. A child `CanvasPainter` draws the opaque foreground label and thin outline.
   They cannot be in the earlier capture. No feedback from previous frames.

Every rendered lens frame requests a fresh capture, independent of lens motion;
there is no stale cache keyed to position. In other modes the effect subtree is
hidden and does not request a backdrop. No effect is marked animated and there
are no timers or explicit redraw requests in the example.

## Geometry, units and limits

This is an idealized rotationally symmetric **plano-aspheric lens**, not
an arbitrary screen distortion. Let radial distance r be measured from its
center in the backdrop plane. Optical lengths are **mm**, with an explicit model
scale of **0.25 mm per logical point** (not the monitor's physical calibration).
Screen x/y point right/down; optical z increases away from the orthographic eye.
Device pixels are divided by `EffectSite::scale` to obtain logical points, then
converted to optical lengths. The computed optical backdrop hit is converted
back to logical/device coordinates to address the captured texture.

- Radius a=32 mm (128 pt). Entrance is
  `z = -3 - 12*(1-r²/a²)²` mm for r≤a; underside z=0; backdrop z=30 mm.
- Orthographic incident rays travel `(0,0,1)` and meet the entrance at their screen
  x/y. Its outward normal is the normalized `(48*x/a²*f, 48*y/a²*f, -1)`,
  where `f=1-r²/a²`. This is the analytical derivative of that same surface.
- Vector Snell uses air→glass at entrance, intersects the internal ray with z=0,
  then uses glass→air at the planar exit and intersects z=30. The implementation
  is non-paraxial geometric ray transport, traced backward by reciprocity.
  The CPU meridional reference reuses the prior lab's vector/refraction math;
  the WGSL implementation is checked against it using actual GPU pixels.
- n=1.00 explicitly gives identity, including texel addressing. The centered
  normal-incidence ray stays centered. Surface slope tends to zero at the rim,
  so the mapping joins the unchanged outside content continuously there.
- Aperture misses do not draw. Internal rays missing the flat bounded underside,
  non-forward exit rays, TIR (negative Snell discriminant), or samples outside the
  visible panel/target produce **opaque black / no transmission**, not a clamped
  edge or fabricated ray. Unsupported side-wall transmission is not invented.
  Default n=1.5 geometry stays transmitting; tests exercise failure parameters.

This is a 2.5D single-view proof over a flat UI plane, not a scene camera/material
system. The quartic asphere has positive central curvature and an inflected, flattened
rim (not a globally convex spherical surface); it is illustrative rather than
a measured commercial lens. It is neither spherical nor an exact thin-lens/paraxial approximation.
There is no dispersion, Fresnel attenuation/reflected environment, absorption,
caustics, multi-bounce transport, diffraction, polarization or lens edge optics.
Black failure handling is explicit termination, not a simulated reflected scene.
The bench remains the separate energy-split experiment. Nearest sampling and a
one-pixel outline are not a claim of production antialiasing quality.

## Verification and measured cost (Apple M4 / macOS / Metal)

All commands use the debug environment above:

```sh
cargo test -p rndr --example optics_lab --no-default-features
cargo test -p rndr --example optics_lab --no-default-features --features parley
# Explicit GPU opt-in; default tests stay CPU-only:
cargo test -p rndr --example optics_lab --no-default-features --features parley -- --ignored --nocapture
cargo build -p rndr --example optics_lab --no-default-features --features parley
cargo clippy -p rndr --example optics_lab --no-default-features --features parley -- -D warnings
rustfmt --edition 2021 --check crates/rndr/examples/optics_lab.rs crates/rndr/examples/optics_lab/{math,bench,lens,lens_gpu}.rs
git diff --check
```

CPU suites: **21 passed**, plus one intentionally ignored native-GPU test. The
original 16 tests are retained; new coverage includes center/index identity,
off-axis symmetry, bending direction, rim continuity, invalid/missing
transmission, mode selection/state preservation, drag through release, active-only
reset and settled state. The GPU test was explicitly run: **1 passed**. It checks
4,372 interior samples per scroll state at 1x and 17,516 at 2x against independently
rendered live backdrop pixels and the shared CPU Snell reference. Index match is
byte-exact; refracted samples allow two colour levels for the sRGB round trip.
Only within 0.001 texel of an integer boundary can either adjacent texel satisfy
the CPU-f64/GPU-f32 comparison. Foreground pixels are byte-exact across IOR.
Scrolled frames must change with fixed geometry. GPU no-transmission and
out-of-bounds cases must be black. No test silently skips an unavailable GPU.

**Measured before any capture optimization**: the existing renderer's
`SceneGpu::run_effect` makes one full-target copy for each registered shown
backdrop slot. The lab has exactly one such slot. `RNDR_LENS_PROBE=1` logs each
successful effect invocation, target/format/scale, estimated 4-byte texture size,
center/IOR and CPU effect encoding time. On the exercised 1x native window:

- 1 capture/frame, **1100×740 BGRA8 sRGB = 3,256,000 bytes (~3.11 MiB)** per copy.
  At 2x this would be 2200×1480 / 13,024,000 bytes; the GPU test exercises 2x.
  This is copy payload, not total memory traffic/allocated memory.
- Native warm **CPU effect encoding 46–58 µs (median 52 µs in the final run)**; cold initial pipeline setup
  ~40 ms (original run), 2.199 ms on relaunch with the warmed driver cache. This timing
  begins **after** RNDR capture allocation/copy encoding, and is **not capture
  duration, full-frame time, GPU execution, or GPU copy time**. There are no GPU
  timestamp queries; GPU capture timing is unmeasured. The device is an Apple M4,
  10-core GPU, Metal 4. No capture pooling/cropping optimization was attempted.
- Final native run: **22 effect callbacks before and after 5 seconds idle**;
  process CPU **0:01.18 → 0:01.18**. The original run's 1-second stack sample has
  **91/91 main-thread samples waiting for native events**. These support idle
  settling, but are a rendered-effect-frame/CPU proxy, **not an exact count of
  redraw requests**. Input can legitimately cause more than one settling frame.
- Disk started around 10 GiB free, about 9 GiB after verification. This checkout
  had no target directory to reuse; one local debug target with debug=0 and
  incremental=0 was used for all builds. No other worktree data was removed.

Full workspace/default-feature/platform matrix was not run. Manifest
redundant-homepage warnings pre-exist. Native process was stopped after testing.

## Native capture evidence and reproduction

All v3 evidence is untracked under **`local-captures/optics-v3/`**, not fixtures:
`final-glass.png`, `final-scroll.png`, `final-matched.png`, `final-drag.png`,
`final-prism.png`, `final-bench.png`, `final-return.png`, `final-reset.png`.
These are actual window captures of the final build (1100×772 including 32 pt
native titlebar), not the offscreen exports. `native-final.log`, `ocr-final.txt`,
`pixel-evidence.txt`, `idle-final.txt`, `gpu-test.log` and test/build/lint logs
record the corresponding machine evidence. Additional `native-*.png` captures
record content changes (`C`) and the first smoke run.

The native wheel event changes scroll 0→72 pt while the lens remains at
(550,390). Pixel comparison finds **7,655 changed interior pixels after scroll**,
**27,554 changed glass-vs-matched interior pixels**, and **zero changed foreground
pixels** across those three native captures. Fast Vision revision-1 OCR supports
the controls/readouts, lens drag to (646,426), and switching back to both earlier
experiments. OCR/pixel comparison does **not** replace visual inspection.
`cognition_image_view` returned image metadata but no viewable pixel attachment
in this execution; **human/owner visual inspection remains a review gap**. No
claim of visual certification is made.

For macOS with Screen Recording and Accessibility permission, a small lab-local
helper posts real CoreGraphics input and reports the window ID. Start/focus,
send `3`, then use its emitted window ID for window-only captures:

```sh
RNDR_LENS_PROBE=1 target/debug/examples/optics_lab --lens > local-captures/optics-v3/demo.log 2>&1 &
pid=$!
osascript -e 'tell application "System Events" to tell process "optics_lab"' -e 'set frontmost to true' -e 'keystroke "3"' -e 'end tell'
swift crates/rndr/examples/optics_lab/native-smoke.swift "$pid"
# Replace WINDOW_ID with the printed window= value:
screencapture -x -o -l WINDOW_ID local-captures/optics-v3/before.png
swift crates/rndr/examples/optics_lab/native-smoke.swift "$pid" scroll
screencapture -x -o -l WINDOW_ID local-captures/optics-v3/after.png
# Further actions: match, drag, prism, reset; keys 2 / 3 switch bench / lens.
swift crates/rndr/examples/optics_lab/native-smoke.swift "$pid" match
swift crates/rndr/examples/optics_lab/native-smoke.swift "$pid" drag
# Observe the probe log twice after settling; it should not gain lens frames.
wc -l local-captures/optics-v3/demo.log; sleep 5; wc -l local-captures/optics-v3/demo.log
kill "$pid"
```

The helper assumes the existing 1100×740 scene and a 32 pt native titlebar, as
exercised; it is a local smoke aid, not portable UI automation. Add a short pause
after input before taking captures. A physical wheel or `J` / `K` also works.

---

# Historical v1/v2 reference (prior implementation and accepted evidence)

The following notes describe the earlier milestones, not restrictions on v3.
Their future-lens bridge is now implemented above.

# Optics lab v2: Prism / Interface Bench

This is the first **optical transport proof**, not a glass UI effect. The larger
outcome is reusable 2.5D optical materials whose appearance follows geometry,
material and light. Liquid Glass is a visual benchmark, not the architecture.
This slice deliberately has no public material API, GPU shader, backdrop work,
new crate, or dependency.

## Run

From the RNDR checkout:

```sh
cargo run -p rndr --example optics_lab --no-default-features --features parley
```

Click the **1 Prism / 2 Interface Bench** header selectors or press `1` / `2`.
Each experiment retains its state when switching. `R` resets only the active
experiment. This is one native app with lab-local dispatch, not a plugin system.

### Prism (original controls)

Drag horizontally below the header with the primary button to rotate the prism
(up to ±0.7 radians). Rotation follows the pointer delta without a press snap.
`D` toggles dispersion; `I` matches the material to air; `S` replaces the prism
with a parallel-sided slab; `N` shows outward normals and interface hit points
for the 550 nm reference ray; `R` resets. Ray paths are always visible. Controls
are combinable; for example rotate, then select slab to see lateral shift.
A sample's TIR is an orange ring at its last hit, with no transmitted segment.
The footer distinguishes transmitted, TIR, miss and invalid samples.

### Interface Bench

Drag horizontally below the header for continuous incidence (0–90°, 5 points per
degree); `A` / `D` decrease/increase by 1°. `[` / `]` change the material IOR by
0.05, bounded to 1.0–2.0; `I` toggles matching (1.0) / glass (1.5). `M` reverses
media direction (air→material / material→air). `R` restores 35°, 1.5, air→glass.
The normal is dashed; arrowheads distinguish incoming/outgoing directions.
Incidence, reflection, transmission and critical angles are measured from the
normal. No critical angle exists for lower/equal-to-higher index transport.

Ivory is incident light; orange is reflection; cyan is transmission. **Ray width
is fixed for legibility and does not encode power**. The linear orange/cyan
meter and numeric percentages encode reflected/transmitted power. A dashed
orange direction is a zero-power reference, not an energetic reflected ray.
At normal incidence incoming/reflected paths coincide; at exact matched grazing
both geometric directions coincide along the interface. These are degenerate
geometries, not displaced rays. TIR shows specular reflection only, R=100%, T=0%,
and explicitly no transmitted ray. At exact critical incidence the tangent
transmitted direction may remain, with zero transmitted power.

RNDR's existing `SurfaceSlot` / `CanvasPainter` records the actual traced line
segments. Colors label wavelengths: no gradient, displacement map, rainbow
texture, or precomputed spectral geometry is used.

Reproducible offscreen GPU exports of the same painter:

```sh
cargo build -p rndr --example optics_lab --no-default-features --features parley
mkdir -p local-captures/optics
target/debug/examples/optics_lab --png local-captures/optics/prism.png --normals
target/debug/examples/optics_lab --png local-captures/optics/dispersion-off.png --no-dispersion --normals
target/debug/examples/optics_lab --png local-captures/optics/matched.png --matched --normals
target/debug/examples/optics_lab --png local-captures/optics/slab.png --slab --angle 25 --normals
target/debug/examples/optics_lab --png local-captures/optics/tir.png --angle -20 --normals
# New bench exports; old prism flags and defaults are unchanged:
target/debug/examples/optics_lab --png local-captures/optics/split.png --bench --incidence 35 --ior 1.5
target/debug/examples/optics_lab --png local-captures/optics/bench-tir.png --bench --reverse --incidence 50 --ior 1.5
target/debug/examples/optics_lab --png local-captures/optics/matched-grazing.png --bench --incidence 90 --ior 1
```

`--angle` is in degrees, bounded to the interaction range; export flags do not
change native startup. Without `parley` the example also builds/runs with RNDR's
builtin text atlas, but bundled Parley text is recommended for legible labels.

## Reference model and boundaries

`math.rs` is pure Rust (no RNDR/GPU dependencies), private to this example:

- Coordinates are logical points, +x right / +y down. The convex vertex order
  has positive signed area (clockwise on screen); edge normals point outward.
- A nearest forward ray/face-segment intersection supplies the hit and normal.
  The entry face is skipped for the second hit, rather than offsetting the
  optical point. Zero-length/parallel segments, zero directions and misses
  do not create a hit. Source is outside the convex volume.
- Vector Snell refraction normalizes inputs, requires a normal opposing the
  incident ray, and returns an explicit transmitted / TIR / invalid result.
  Entry uses air → glass; exit flips the outward normal for glass → air.
  The discriminant has a 1e-7 roundoff tolerance at critical incidence.
- Cauchy **n(λ) = 1.58 + 0.0120 / λ²**, λ in micrometres. These are illustrative
  flint-like coefficients (n420 ≈ 1.648, n680 ≈ 1.606), not a fit to a named
  commercial glass. The stronger, plausible dispersion makes this small lab's
  fan visible without magnifying optical offsets. Air is 1.0. Dispersion-off
  uses n550 for every sample; index matching overrides both to 1.0.
- 27 samples cover 420–680 nm at 10 nm spacing. Their RGB labels are illustrative,
  not spectral colorimetry. Overlapping strokes use ordinary RNDR compositing,
  **not** additive spectral-energy mixing. In collapsed/matched modes the
  coincident rays are drawn white for readability.
- The projection is the vertical line x=900. Forward crossings are marked only
  within its visible extent. The outgoing direction is still drawn if it misses
  that extent; a visible endpoint is not evidence of hitting the projection.
  Drawing length is bounded to 1800 points; it does not affect the math.

Both experiments assume **ideal lossless planar dielectrics and geometric rays**,
with no polarization-state tracking, absorption, scattering, finite beam profile,
interference, diffraction or other wave effects. The bench computes exact
unpolarized dielectric Fresnel reflectance, **R = (Rs + Rp)/2**, using the squared
s/p field reflection ratios. **T = 1 − R is transmitted power**, not an E-field
amplitude; the interface is lossless. Inputs/directions are validated and
normalized. Matching is special-cased, including the grazing 0/0 limit (R=0,
T=1). Above-critical incidence strictly suppresses transmission. The bench
shares `V` and `refract` with the prism; its power calculation does not change
the proven prism trace or recursively branch its rays.

In the **prism only**, TIR terminates the two-interface trace; no internal bounces,
Fresnel intensity weighting or reflected branches are drawn. Vertex normals are discontinuous: exact corner hits
use deterministic first-face ordering, not a claim of physical corner optics.
This is a fixed 1100×740 logical-point lab (smaller windows clip, not re-layout).
Normals/rays follow the same rotated analytical geometry; the tinted polygon
is only a cross-section marker, not a simulated glass surface appearance.

## Verification recorded on macOS / Metal

```sh
cargo test -p rndr --example optics_lab --no-default-features
cargo test -p rndr --example optics_lab --no-default-features --features parley
cargo build -p rndr --example optics_lab --no-default-features --features parley
cargo clippy -p rndr --example optics_lab --no-default-features --features parley -- -D warnings
rustfmt --edition 2021 --check crates/rndr/examples/optics_lab.rs crates/rndr/examples/optics_lab/math.rs crates/rndr/examples/optics_lab/bench.rs
git diff --check
```

16 tests (original 11 preserved) cover red/blue ordering, dispersion-off collapse **with bending**, index
matching, shifted but parallel slab exits at both signs of rotation, scalar
Snell and reversibility, normal incidence/unit normals, explicit TIR without
an outgoing ray, degenerate/missed/NaN inputs, and finite traces over 846
shape/rotation/wavelength cases. Input tests cover chronological mode toggles,
release filtering, sustained drag after the transient press edge, and stable
state after release. Cargo reports existing redundant-homepage manifest warnings.

New tests cover ~4%/96% at air/glass normal incidence (n=1.5), matching including
exact grazing, incidence/reflection equality, vector Snell directions, exact
s/p rather than Schlick at 30°, rotated normals, critical angle 41.8103°, strict
above-critical TIR (including 1e-10 rad above), invalid inputs, and 14,416
angle/index combinations with finite bounded coefficients, unit rays and
R+T=1. Input tests exercise bench selection, media/IOR keys, sustained drag,
release settling and click-switching back without changing prism state.

### v2 evidence

Untracked `local-captures/optics-v2/` contains Parley GPU exports `split.png`,
`tir.png`, `matched-grazing.png`, `prism.png`; native captures `native-split.png`,
`native-tir.png`, `native-prism.png`; test/build/lint/native logs and the smoke
script `native-smoke.swift`. Native smoke used System Events to focus this
process and send `2`, then `M`; CoreGraphics down/10 drag events/up changed
incidence 35→50°, then a click on Prism returned to the original scene.
Ordinary split and TIR evidence were captured from the actual native window,
not just an offscreen renderer. Fast Vision OCR (revision 1) confirms native
35° R=4.31% / T=95.69%; reversed 50° R=100% / T=0%, critical 41.81° and
"no transmitted ray"; Prism with 27 transmitted samples after click switching;
and matching at 50° with R=0% / T=100% after `2]i`. The default accurate OCR
backend failed on this host (e5rt error); fast revision 1 succeeded. Image-view
calls returned artifact metadata without exposing pixels in this executor turn,
so **human/owner visual inspection of the captured geometry remains a gap**;
OCR and capture success are not full visual certification. Only macOS/Metal
was exercised.

Native smoke commands used after the build (helper scripts are untracked evidence):

```sh
target/debug/examples/optics_lab > local-captures/optics-v2/native.log 2>&1 &
echo $! > local-captures/optics-v2/native.pid
osascript -e 'tell application "System Events" to tell process "optics_lab"' -e 'set frontmost to true' -e 'keystroke "2"' -e 'end tell'
swift local-captures/optics-v2/native-smoke.swift "$(cat local-captures/optics-v2/native.pid)"
# window ID from helper output; capture ordinary split with screencapture -x -l ID
osascript -e 'tell application "System Events" to tell process "optics_lab" to keystroke "m"'
swift local-captures/optics-v2/native-smoke.swift "$(cat local-captures/optics-v2/native.pid)" drag
# capture TIR with screencapture -x -l ID
swift local-captures/optics-v2/native-smoke.swift "$(cat local-captures/optics-v2/native.pid)" click
# capture returned Prism; send 2]i and capture matching
swift local-captures/optics-v2/read-capture.swift local-captures/optics-v2/native-{split,tir,prism,match}.png
ps -p "$(cat local-captures/optics-v2/native.pid)" -o pid=,time=
sleep 5
ps -p "$(cat local-captures/optics-v2/native.pid)" -o pid=,time=
sample "$(cat local-captures/optics-v2/native.pid)" 1 10 -file local-captures/optics-v2/idle-sample.txt
kill "$(cat local-captures/optics-v2/native.pid)"
```

v2 settled in the matching bench: CPU time stayed 0:00.53 across five seconds;
91/91 main-thread samples were waiting in AppKit's event/Mach-message path.
No exact frame-request counter was added. Disk went from 13 GiB to 10 GiB free;
only the existing debug target/profile was used, and no other worktree data
was removed.

### Accepted v1 evidence (historical; not rerun as v2 certification)

Original native smoke: launched the window; sent N/D/I/R/S through macOS System
Events; used CoreGraphics mouse-down/10 drag events/up to rotate +11.5°;
window-scoped screenshots show rotation, collapsed-but-bent output, matched
straight output and parallel slab output. Offscreen screenshots also show the
spectral fan and all-27-sample TIR at −20°. Evidence is untracked under
`local-captures/optics/` (not a source fixture or CI golden).

**Settling:** neither experiment installs timers, animation, live values,
effects or redraw requests. v2 input tests confirm stable state after release.
The following runtime measurement is from accepted v1 (the native runner uses
event-driven waiting):
After release, process CPU time stayed 0:00.40 across a 5-second idle interval;
a 1-second/10ms native stack sample found all 90 main-thread samples blocked
waiting for an AppKit event / Mach message, not rendering. This supports actual
idle settling on this Mac; it is not an instrumented frame-request count or a
cross-platform performance certification.

Full workspace/default-feature/platform matrix was not run for this lab-only
change. Native interaction and GPU smoke were tested only on macOS/Metal.

## Smallest bridge to the future lens

Keep the transport math lab-local until another real consumer establishes the
boundary. Next use an orthographic viewing ray, an analytical bounded-slope
height-field normal at the top and flat underside, and intersect the exiting
ray with a backdrop plane. Feed that **computed sample coordinate** to one
existing backdrop-enabled RNDR effect. Carry matching-index / normal-incidence /
TIR tests forward, then verify a stationary lens over scrolling content. This
adds 2.5D surface geometry and sampling, not a new layout, animation, material
API, or capture authority. Lighting/Fresnel can then reuse those same normals.
