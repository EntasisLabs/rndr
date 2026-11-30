# Glass Bench / Optics Lab v4

The fourth mode completes both stages in one bench: a draggable, squashable glass
body and lamp, then a neighboring body that joins the **same optical volume**.
Prism (`1`), Interface (`2`) and Live Backdrop Lens (`3`) retain their own state,
controls and transport. Everything new is private to this example. No renderer,
public API, dependency, publishing, or integration change is included.

## Run and a short demo

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo run -p rndr --example optics_lab --no-default-features --features parley -- --glass
```

The scene is 1100×740 logical points; smaller windows clip rather than reflow.
Select **4 Glass Bench** or press `4` from any prior mode.

A roughly one-minute demonstration:

1. Start with one body. Drag the **gold lamp** from (350,260) toward (560,230).
   The specular image moves on the surface; the transmitted receiver patch
   changes too. The window strip is a separate directional environment.
2. Click **D Stretch**, then **A Squash** a few times. Drag the body. Its apparent
   background, reflections, highlight and receiver transport use that new shape.
3. Press `I`: n=1.00 removes distortion, reflected radiance and concentration.
   The desk still receives broad direct illumination. Press `I` again.
   `F` isolates reflected environmental/lamp radiance; `C` isolates receiver light.
4. Press `B` to add the body at (740,365), then drag it to about (620,355).
   The footer changes from two disjoint volumes to **CONNECTED / no overlap
   interface**. Pull it apart again to reverse the topology change.
5. Press `N` for the x/z path view, then `T` for an initially trapped internal
   probe. **Orange is TIR; pink is a budget cutoff, not TIR.** `[` / `]` vary
   the per-branch interface budget from 1 to 6. The counter counts all split-tree
   hit events, so it can exceed that per-branch budget. Press `U` for a central
   horizontal union traversal: when merged, its hit markers/green normals occur
   only on the two exterior sides, never at either former overlap surface.
6. `V` changes actual RNDR lettering GLASS ↔ LIGHT and its revision; scroll or
   `J`/`K` moves the lettering behind the glass. The foreground UI pill crosses
   the glass but is never refracted. Switch `1`, `2`, `3`, `4`: state is retained.
   `R` resets only the active experiment.

All ten main controls are clickable in-frame. `A`/`D` alter the x radius in
8-point steps (78..168), with inverse y scaling to preserve volume; z stays 52.
The lamp and both bodies use anchored pointer deltas, including the release
position. There are no timers, animated effects, spring simulations, or idle
redraw requests in this mode.

### Reproducible exports

Build once with the flags above, then:

```sh
mkdir -p local-captures/glass-bench
target/debug/examples/optics_lab --glass --png local-captures/glass-bench/export-single.png
target/debug/examples/optics_lab --glass --second --png local-captures/glass-bench/export-second.png
target/debug/examples/optics_lab --glass --merged --png local-captures/glass-bench/export-merged.png
target/debug/examples/optics_lab --glass --merged --squash --paths --png local-captures/glass-bench/export-shape.png
target/debug/examples/optics_lab --glass --merged --paths --trapped --budget 3 --png local-captures/glass-bench/export-tir.png
target/debug/examples/optics_lab --glass --matched --budget 1 --png local-captures/glass-bench/export-matched.png
# Independent reflection / receiver-light isolation:
target/debug/examples/optics_lab --glass --no-reflection --png local-captures/glass-bench/export-no-reflection.png
target/debug/examples/optics_lab --glass --no-caustic --png local-captures/glass-bench/export-no-caustic.png
```

## Model, energy, and deliberate approximations

### One boundary, not overlapping lens effects

Coordinates are logical points, +x right, +y down and +z toward the receiver.
An orthographic viewing ray starts at z=−300. Each body is an ellipsoid centered
at z=0 with default radii (118,94,52). Both share the current deformed radii and
index. The optical solid is their **CSG union**, not two independently shaded
layers. Each analytic ray/ellipsoid contributes an occupied ray interval;
intervals are sorted and merged before choosing an exterior entry or exit.
A shared 0.001-point contact/self-hit resolution removes coincident interior
endpoints; a dimensionless 1e-6 radial tangency band rejects f32 roundoff chords.
The chosen endpoint supplies the outward gradient normal of that same body.
CPU lamp/debug transport and WGSL view transport use this construction.

This is genuine connected-volume coalescence, but **not a surface-tension fluid
solver or smooth metaball blend**. The exterior has a real normal crease where
ellipsoids meet; interior traversal is seam-free. Exact tangencies/corners are
geometric degeneracies, not a claim of smooth liquid optics. CPU/f32 shader
interior classification tolerances are 1e−7/1e−6 in normalized squared radius;
a 0.01-point forward-hit epsilon prevents self-intersection. Those tolerances
can affect extremely thin grazing paths, not a hidden overlap interface.
The debug outline is the projected exterior silhouette, with overlap contours
removed. Its ray positions and green normals come from actual traced hits.

### Exact dielectric split, bounded continuation

At every real interface, the Snell discriminant determines transmission or TIR.
Unpolarized dielectric Fresnel is `(Rs² + Rp²)/2`, not a painted rim or Schlick
mask. Each incident energy splits into R and 1−R. Both branches seek the next
union interface, including glass reached after an external reflection and
internal TIR continuations. Equal indices bypass the optical boundary entirely,
including at the minimum budget.

The tree has at most six interfaces **per branch** (127 visited nodes maximum).
WGSL uses an eight-entry depth-first stack; CPU transport has the same budget.
No small-energy branch is discarded by the solver. Residual energy at a
still-intersecting budget endpoint is explicitly `cutoff`, distinct from TIR.
Cutoff contributes no invented environment or transmission. Very weak debug
strokes (<1e−4 incident energy) are omitted only from the overlay, not transport.
The paths are illustrative geometric rays, not a full spectral/wave solution:
no absorption, scattering, diffraction, interference or polarization tracking.

### A directional window and the current RNDR scene

Escaping upper-hemisphere rays look up a finite angular cool window strip with
mullions against a darker environment, using their **actual reflected outgoing
directions**. This creates strong grazing reflections through Fresnel, not an
edge-distance function. A ray whose reflection sees the lamp's finite luminous
sphere gets a warm specular highlight. There is no normal-map or glow-sprite
stand-in. The on-screen gold handle is a foreground control, not that highlight.

Escaping forward rays intersect the effective matte/backdrop plane z=180 and
sample the **current native RNDR backdrop** using the existing
`EffectSlot::with_backdrop()`. The large lettering, ledger, revisions and scroll
are real canvas text behind this slot. The foreground pill/handles/debug are
painted after it. Transmission outside the finite desk returns a declared dark
environment, not clamped/repeated edge pixels. Air-to-air escaped radiance uses
lossless split weights; this is a display-oriented geometric model, not calibrated
spectral radiometry or a general scene illumination/material system.

### One lamp, actual forward energy, finite receiver

The lamp is a luminous sphere of radius **14 points**, centered at the draggable
(x,y,−320). The **same center and radius** drive the shader's ray/sphere highlight
lookup and CPU emission samples. Highlight edge feathering is display antialiasing.
The settled bundle uses 208×104 direction cells × 4 stratified samples =
**86,528 rays**; manipulation uses one coherent source sample per cell (21,632).
Each ray starts on the near surface of the radius-14 sphere, sampled uniformly
in its exact visible solid-angle cap. Weight is `dA * cos(theta) * Omega / (pi R²)`
with `Omega = 2 pi (1-sqrt(1-R²/distance²))`, evaluated stably. Aperture subcells
and low-discrepancy source coordinates are fixed across poses. There is no blur,
temporal history, exposure fit or post-transport jitter. High-reference error
and subpixel-motion convergence, including residual grain, are quantified in
[GLASS_POLISH.md](GLASS_POLISH.md).

The bundle is traced forward through the *current union*, with Fresnel energy
splits and reflected continuations. Escaping forward energy is bilinearly
accumulated into a 208×104 receiver grid with 5-point cells. Energy outside the
receiver/aperture is not silently wrapped. The accounting is
`input = received + escaped + cutoff`, checked deterministically. Here `escaped`
includes upward/backward rays and out-of-panel deposition; `input` is only the
modeled finite lamp cone, not the total isotropic lamp output.

The common display exposure is 15000, divided by the 25-point cell area. WGSL
reconstructs the deposited grid bilinearly and applies `1−exp(−0.9 E)` with an
illustrative warm RGB response on the matte desk. This compresses highlights for
display; it **does not choose a focus location or paint a caustic blob**. The
same exposure, source quadrature and reconstruction are used at index match.
Matching leaves direct, broadly varying lamp illumination but no focused patch.
It does not mean turning the lamp off. The footer reports the peak and matched
baseline at the same lamp position, before that display compression. The matched
peak diagnostic uses the analytic spherical-emitter irradiance, not a second
redundant traced solve; the matched rendered grid still uses the same quadrature.

## Verification and evidence

**Current physics/interaction pass:** see [GLASS_POLISH.md](GLASS_POLISH.md) for
commands, final measurements, current tests and `local-captures/glass-polish/`.
The records below describe the original all-five-features baseline at `58b45a3`.

Run from this isolated checkout; the evidence directory is intentionally ignored,
not a new checked-in screenshot archive:

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo test -p rndr --example optics_lab --no-default-features --features parley -- --nocapture
cargo test -p rndr --example optics_lab --no-default-features --features parley -- --ignored --nocapture
cargo test -p rndr --example optics_lab --no-default-features -- --nocapture
cargo clippy -p rndr --example optics_lab --no-default-features --features parley -- -D warnings
cargo build -p rndr --example optics_lab --no-default-features --features parley
cargo fmt --all --check
git diff --check
```

The deterministic suite has 26 passed, with two GPU tests explicitly opt-in.
Both GPU tests pass on this Mac/Metal, including the unchanged Live Lens test.
New coverage includes 3D coefficients against the independent prior planar
reference, grazing and matched indices, split energy/unit directions, TIR,
bounce bounds, connected-union entry/exit with no phantom overlap crossing,
changed normals under deformation, finite spherical emission, lamp motion,
focused receiver versus matched/absent baseline, and chronological control/
mode/drag/release settling. The 200×100 reference bundle's focused peak is
1.760 versus matched 0.0611, **28.8×** (different quadrature resolution from UI).

The opt-in Glass GPU test compares representative rendered RGB against an f64
CPU radiance reference over matched, low-budget matched/disjoint, single,
changed/scrolled live content, merged, deformed/moved-lamp and cutoff scenes at
1× and 2×. Every checked sample must agree within three 8-bit channel units;
there is **no percentage failure allowance**. Foreground controls are excluded
from that optical reference and tested separately against the exact same scene
with optical composition removed: **zero differing foreground pixels**, including
the region actually over glass. This is a representative numerical check, not a
claim of exhaustive per-pixel equivalence at grazing degeneracies.

`local-captures/glass-bench/` contains:

- `tests.log`, `no-features-tests.log`, `gpu-test.log`, `build.log`, `clippy.log`,
  `fmt.log`: exact gate output. Existing redundant-homepage manifest warnings remain.
- `gpu-*.png`: GPU reference scene exports, generated by the opt-in test.
- `native-clean.png`: clean launch before any focus or mode key;
  `native-single/lamp/shape/body/second/merged/paths/tir/budget/matched/content.png`:
  actual window captures after real CoreGraphics input, not offscreen exports.
  `native-live-glass.png` changes/scrolls the source under n=1.50 glass, and
  `native-union.png` isolates exterior-only traversal through the joined volume.
- `native-prism/interface/lens/restored/final.png`: prior modes and return/reset.
- `native.log`, `interactions.log`, `window.txt`, `startup-ocr.txt`, `native-ocr.txt`,
  `pixel-evidence.txt`: probe, native readout and pixel evidence. Fast Vision
  revision-1 OCR is noisy and supplements, rather than replaces, inspected pixels.
- `idle.txt`, `idle-sample.txt`, `perf-summary.txt`: bounded performance evidence.
- `native-sequence.sh`, `pixels.swift`, `read-capture.swift`: exact local smoke and
  analysis commands. `initial/`, `initial-gpu/`, `pre-content/` and `pre-union/` preserve earlier development
  captures rather than representing the final model.

Final native merged, matched and debug captures should be reviewed as the visual
acceptance artifact. Finite photon sampling, the 5-point grid and the hard-union
crease are visible limitations, not hidden smoothing claims. Only macOS/Metal
was exercised; the full workspace/default-feature/platform matrix was not run.

### Native reproduction and startup

The tracked `glass-smoke.swift` posts real keyboard/mouse input and reports the
window ID. It assumes this lab's logical scene and 32-point native titlebar;
Accessibility and Screen Recording permission are required.

```sh
D=local-captures/glass-bench
mkdir -p "$D"
swiftc crates/rndr/examples/optics_lab/glass-smoke.swift -o "$D/smoke"
RNDR_GLASS_PROBE=1 target/debug/examples/optics_lab --glass > "$D/native.log" 2>&1 &
pid=$!
# Wait for the window, report its ID, capture BEFORE focus/keys.
sleep 3
"$D/smoke" "$pid"
# Use the emitted window= value:
screencapture -x -o -l WINDOW_ID "$D/native-clean.png"
"$D/smoke" "$pid" focus
"$D/smoke" "$pid" lamp
"$D/smoke" "$pid" shape
"$D/smoke" "$pid" body
"$D/smoke" "$pid" key:r
"$D/smoke" "$pid" key:b
"$D/smoke" "$pid" merge
"$D/smoke" "$pid" key:u
# Capture the union traversal, then switch to the separate TIR diagnostic:
"$D/smoke" "$pid" key:t
"$D/smoke" "$pid" 'key:[[['
"$D/smoke" "$pid" key:i
"$D/smoke" "$pid" key:vj
"$D/smoke" "$pid" key:123
"$D/smoke" "$pid" click4
# Pause briefly after each interaction and capture the corresponding window.
# The evidence native-sequence.sh gives the exact exercised ordering/captures.
wc -l "$D/native.log"; ps -p "$pid" -o pid=,time=,%cpu=,rss=
sleep 5
wc -l "$D/native.log"; ps -p "$pid" -o pid=,time=,%cpu=,rss=
sample "$pid" 1 10 -file "$D/idle-sample.txt"
kill "$pid"
```

Clean native `--glass` startup worked without a wake key in this execution.
The earlier Live Lens startup needing `3` was not reproduced here. If a host
still opens an unpainted scene, focus and press **4** (or click Glass Bench);
record the incident rather than treating that workaround as a renderer fix.
No unrelated renderer wake redesign is bundled.

### Performance limits and honest scope

The exercised warm-run limits are **forward solve + matched baseline p95 <60 ms,
max <100 ms; effect CPU encode p95 <2 ms, max <8 ms**. The cold first encode
includes pipeline compilation and is reported separately, not hidden in a warm
average. `RNDR_GLASS_PROBE` records these durations. Geometry/lamp/index/budget
changes recompute the bundle; content/scroll/isolation/debug changes reuse it.
The receiver texture is small (86,528 bytes) and is uploaded on an actual draw.
The full native backdrop is 1100×740 in the exercised 1× window (about 3.1 MiB
for RGBA8, excluding GPU intermediates). GPU tests also exercise 2× output.

After reset/settling, the idle limit is no new Glass effect draw probe entries
and process CPU delta ≤0.02 s over five seconds. A main-thread native stack
sample must show event waiting rather than a render loop. These are bounded
idle/CPU observations: **not exact frame-request or backdrop-capture counters,
GPU timings, event-to-present latency, a 60-fps guarantee, or platform-wide
performance certification**. See the exact measurements in `perf-summary.txt`
and `idle.txt`. On this Apple M4/macOS 27.0.1 run: 58 solves, median 25.823 ms,
p95 37.893 ms, max 38.342 ms; 78 warm encodes, p95 0.831 ms, max 0.873 ms.
The first encode in this final process was 5.739 ms (driver caches may already
be warm); an earlier fresh pipeline run took 143.286 ms. Over the final five
settled seconds, the effect log stayed at 137 lines and process CPU stayed at
4.69 s. These meet the stated limits, not an exact capture/request count.
The GPU reference checked 16,241 RGB samples. Native live refracted content
changed 12,632/20,350 sampled-region pixels while the 4,520 foreground-pill
pixels stayed identical.

One shared low-debug target was used, with no release builds,
other-worktree cleanup or user-data deletion; approximately 7.5 GiB remained
free after build/test verification.
