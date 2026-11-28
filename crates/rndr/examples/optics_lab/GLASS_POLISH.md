# Glass Bench physics and interaction polish

Baseline: `58b45a32175a0ceab125f2db0782e545f5116e0b`. Work is isolated on
`worktree/rndr-glass-bench-physics-and-interaction-polish`; not pushed or integrated.
The exact reviewed commit and source/evidence hashes are in the ignored evidence
manifest, `local-captures/glass-polish/manifest.json`.

The interrupted run's successful edits and baseline artifacts were preserved,
inspected and retested, not reset/restarted. This pass changes only this example.
Layout, default lamp/body pose, exposure, 5-point receiver basis, existing keyboard
controls, all three previous modes, live backdrop and foreground isolation remain.

## Model changes

- Uniform sampling of the **exact visible solid-angle cap of the radius-14 sphere**,
  rather than one approximate projected-disk origin/center weight. The sample
  starts at the near sphere surface. Rationalized cap arithmetic avoids distant
  source cancellation. Radiance normalization retains the old far-field intensity.
- Independent aperture/source quadrature: fixed low-discrepancy source coordinates
  and stratified aperture subcells. No pose/frame seed, snapping, temporal blending,
  receiver blur, exposure adjustment or image-space focus placement.
- Settled: 208×104×4 = **86,528** rays. Drag preview: 208×104×1 = **21,632**.
  Geometry/highlights always use current input. An unchanged press preserves the
  settled field. Motion switches to preview; release/cancel settles the latest
  geometry at full quality even when no final move event was delivered.
- The matched peak footer uses analytic spherical-emitter irradiance instead of
  paying for a second traced solve. Matched rendered illumination still uses the
  same quadrature and energy deposition as refracting glass.
- CPU and WGSL merge occupied ray intervals **before** selecting an exterior
  endpoint/normal. Contact and self-hit resolution are both 0.001 logical point.
  Gaps below that resolution are intentionally treated as contact; larger gaps
  retain both air/glass boundaries. Tangents do not change medium. A shared
  dimensionless 1e-6 radial roundoff band prevents Metal f32 exact tangents from
  becoming false short chords (less than 0.0001-point radial distance here).
  There is no silhouette offset, smooth-union blend or scene restaging.
- Lamp/body grabs retain the press offset. Overlap picking selects the visible
  front surface, deterministic A on ties. The cyan right-rim handle reshapes with
  an anchored delta and preserves xy area/volume, just like A/D. Geometry keys,
  reset and mode switches cancel old grabs; focus-loss input settles at the last
  known pointer position. Right/non-left input cannot continue a left grab.
- Solves are synchronously owned by the input state. No background result can
  arrive after reset/release or overwrite newer geometry. No worker, timer or
  idle continuation was introduced.

## Reproducible gates

Run at the checkout root. The measured host was Apple M4 / macOS / Metal, dev
profile, no debug info, no incremental compilation. No release build or cache
cleanup was used. This checkout reused the existing warm target:

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
# Optional; omit to use a local target if there is sufficient disk space.
export CARGO_TARGET_DIR='../rndr-optics-lab-glass-bench/target'
cargo build -p rndr --example optics_lab --no-default-features --features parley
cargo test -p rndr --example optics_lab --no-default-features --features parley -- --nocapture
cargo test -p rndr --example optics_lab --no-default-features --features parley -- --ignored --nocapture
cargo test -p rndr --example optics_lab --no-default-features -- --nocapture
cargo clippy -p rndr --example optics_lab --no-default-features --features parley -- -D warnings
cargo fmt --all --check
git diff --check
python3 crates/rndr/examples/optics_lab/glass-measure.py
```

Results: **29 deterministic tests passed** with Parley and again without features;
**3 native GPU tests passed**. Existing manifest warnings remain; strict Clippy,
formatting and diff checks pass. The opt-in tests include the previous Live Lens.
The direct boundary test extracts the production WGSL `hit` verbatim and compares
**70** CPU/GPU hit/miss, position and normal probes: exact contact, small gap,
overlap, self-hit sequences, exact tangent, near tangent and miss. Position/normal
tolerances are 0.02 point / 0.002; hit/miss classification must agree exactly.

The rendered Glass test checks **22,622 RGB samples** across ten scenes at 1×/2×,
including ±0.02-point contact sequences, with at most three channel units error
and no failure allowance. The foreground patch has **zero differing pixels**
against the same scene without optical composition. Foreground shape controls are
excluded from the optical RGB reference, as are the prior foreground controls.
Additional tests prove bit-repeatable deposition, anchored lamp/body/shape grabs,
release-only final movement, exact settled grid equality, cancellation/reset/mode
preservation, energy balance, and no re-solve for idle/content/display-only edits.

### Convergence and subpixel response

`glass-measure.py` reads baseline math **from Git**, builds both versions into a
small dependency-free probe, saves grids and CSV, and asserts the improvement.
References use the final physical kernel/exposure: 832×416×4 = 1,384,448 rays
(16× settled) and 416×208×8 = 692,224 (8×). The latter estimates reference
uncertainty; neither is called exact ground truth. Source/aperture coordinates
remain fixed at each quality across poses. A 0.25-point body/lamp translation
(and −0.125-point lamp y change) is much smaller than one receiver cell.

All values below are percentages. Grid error is `||grid-ref||₂ / ||ref||₂`.
Step error is `||delta_grid-delta_ref||₂ / ||ref||₂`, where each delta is
its moved-pose grid minus its original-pose grid. It measures spurious response,
not a reward for freezing a caustic that should move.

| Pose | Baseline grid error | Settled grid error | 8× vs 16× uncertainty | Baseline step error | Settled step error |
|---|---:|---:|---:|---:|---:|
| single | 9.6503 | 4.8263 | 1.4985 | 3.2262 | 1.7077 |
| near contact | 10.0540 | 4.9560 | 1.5779 | 3.6367 | 1.8702 |
| merged | 9.9373 | 4.7645 | 1.5467 | 3.5644 | 1.8253 |
| deformed + moved lamp | 19.1567 | 8.5717 | 2.7109 | 4.6713 | 2.2289 |
| matched index | 1.7065 | 0.2563 | 0.0420 | 0.0009 | 0.0003 |

Assertions require settled error below 65% of baseline in every pose, reference
uncertainty below settled error, refracting subpixel-step error below 65% of
baseline, and energy balance within 1e-9. The accounting residual over all saved
methods/reference poses is below 3e-13. Preview grain remains approximately
baseline-level (10–18.5% grid error for refracting poses), not settled-level.
Matched edge accounting changes because stratified aperture rays can deposit
partly beyond the finite grid; that energy is counted as escaped, not lost.

## Native manipulation and timing

`glass-smoke.swift` posts real CoreGraphics mouse/key events into the native
window; it requires Accessibility/Screen Recording and assumes a 32-point
macOS titlebar. New actions: `offset-lamp`, `offset-body`, `shape`, `burst-lamp`,
`cancel` (focus loss via Finder). Reset before each action.

```sh
D=local-captures/glass-polish
mkdir -p "$D"
swiftc crates/rndr/examples/optics_lab/glass-smoke.swift -o "$D/smoke"
RNDR_GLASS_PROBE=1 RNDR_EFFECT_PROBE=1 \
  "$CARGO_TARGET_DIR/debug/examples/optics_lab" --glass > "$D/native.log" 2>&1 &
pid=$!
echo "$pid" > "$D/native.pid"
sleep 2
"$D/smoke" "$pid"  # emits window=; capture before focus if desired
"$D/smoke" "$pid" focus
"$D/smoke" "$pid" key:r
"$D/smoke" "$pid" offset-lamp
"$D/smoke" "$pid" key:r
"$D/smoke" "$pid" burst-lamp
# Other actions: offset-body shape cancel; key:rb then merge; key:rvj1234.
# Actual full sequences are saved as native-sequence.sh / baseline-sequence.sh.
```

Final native settled logs prove: offset lamp (390,285), offset body (473,362),
shape x-radius 148, burst lamp final release (391,281), focus-cancel body (490,370).
The burst posts 40 moves at 4 ms spacing and a distinct final release position;
the final settled field uses that release, not the last rendered preview.
Merging, union debug, previous modes and live-content restore/reset were also
exercised and captured. The native app is left open in the default single pose.

| Native CPU measure | Baseline | Final |
|---|---:|---:|
| input solve p50 | 25.244 ms (48) | drag 18.452 ms (53) |
| input solve p95 | 37.598 ms | drag 28.792 ms |
| input solve max | 46.876 ms | drag 28.964 ms |
| exact settled solve p50 / max | same baseline quality | 76.272 / 116.703 ms (14) |
| warm effect encode p95 / max | 0.803 / 1.330 ms | 0.834 / 1.230 ms |

Baseline ran the same offset/burst/cancel/merge inputs, using the executable
preserved before solver edits. Final additionally exercised the shape handle.
These are bounded CPU probe observations, not equal event counts, input-to-photon
latency, GPU time or presentation timing. First effect encode (pipeline creation)
is excluded from warm encode metrics. The exact settled solve intentionally
costs more; it blocks the event thread for up to 117 ms on this run. There is no
60-fps or stall-free claim. During five settled seconds, effect-log line count
stayed 148; process CPU increased from 5.21 to 5.22 seconds (not literal zero).

To regenerate the baseline native executable without resetting this worktree,
export `git archive 58b45a32175a0ceab125f2db0782e545f5116e0b` into a separate
scratch folder, build there with the same flags and an absolute target path,
then copy `target/debug/examples/optics_lab` into the evidence directory before
rebuilding final. Run the same tracked smoke driver against each PID. The saved
`baseline-optics_lab` SHA-256 is
`58f8b716645aa2b84319c66523d9fd27e7c17a0362c9ba1eda71b9f31c70c01c`.

## Evidence and remaining limits

`local-captures/glass-polish/` is intentionally ignored, not committed binary
bloat. It contains `manifest.json`, `metrics.csv`, raw little-endian f32 grids,
`measure.rs`, baseline math from Git, gate logs, native action/solve logs,
`summary.json`, `summarize.py`, native sequence scripts, baseline/final executables,
`native-clean/final/restored/contact.png` and offset/body/shape/burst/cancel captures.
GPU exports are in the example's existing `local-captures/glass-bench/gpu-*.png`.
Owner review should include those actual native captures; image-view receipts in
this runtime returned artifact metadata rather than visible pixels, so this is
numerical/native-input acceptance, not independent aesthetic/visual sign-off.

Finite quadrature grain and 5-point receiver reconstruction remain visible;
references still differ by up to 2.71%. Preview noise is not eliminated. The
hard-union crease, six-interface cutoff, finite aperture, orthographic view and
lossless geometric-optics/no-wave/no-scattering assumptions remain. Sub-0.001
contacts and near-exact tangency are numerical resolutions, not fluid geometry.
The full platform/default-feature/workspace matrix was not run; only macOS Metal
was exercised. No renderer-wide scheduling change, layout/pose staging, push or
integration is part of this pass.
