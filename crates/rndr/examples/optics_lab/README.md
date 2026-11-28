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
