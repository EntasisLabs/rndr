# Optics lab 01: analytical prism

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

Drag horizontally below the header with the primary button to rotate the prism
(up to ±0.7 radians). Rotation follows the pointer delta without a press snap.
`D` toggles dispersion; `I` matches the material to air; `S` replaces the prism
with a parallel-sided slab; `N` shows outward normals and interface hit points
for the 550 nm reference ray; `R` resets. Ray paths are always visible. Controls
are combinable; for example rotate, then select slab to see lateral shift.
A sample's TIR is an orange ring at its last hit, with no transmitted segment.
The footer distinguishes transmitted, TIR, miss and invalid samples.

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

TIR **terminates** this two-interface trace; there are no internal bounces,
Fresnel intensities, reflection paths, absorption, scattering, finite beam
profile, or wave optics. Vertex normals are discontinuous: exact corner hits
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
rustfmt --edition 2021 --check crates/rndr/examples/optics_lab.rs crates/rndr/examples/optics_lab/math.rs
git diff --check
```

11 tests cover red/blue ordering, dispersion-off collapse **with bending**, index
matching, shifted but parallel slab exits at both signs of rotation, scalar
Snell and reversibility, normal incidence/unit normals, explicit TIR without
an outgoing ray, degenerate/missed/NaN inputs, and finite traces over 846
shape/rotation/wavelength cases. Input tests cover chronological mode toggles,
release filtering, sustained drag after the transient press edge, and stable
state after release. Cargo reports existing redundant-homepage manifest warnings.

Actual native smoke: launched the window; sent N/D/I/R/S through macOS System
Events; used CoreGraphics mouse-down/10 drag events/up to rotate +11.5°;
window-scoped screenshots show rotation, collapsed-but-bent output, matched
straight output and parallel slab output. Offscreen screenshots also show the
spectral fan and all-27-sample TIR at −20°. Evidence is untracked under
`local-captures/optics/` (not a source fixture or CI golden).

**Settling:** no timers, animation, live values, effects or redraw requests are
installed by this lab. It uses the native runner's event-driven wait behavior.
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
