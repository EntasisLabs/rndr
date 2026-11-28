# 2.5D Prism — owner review evidence

Baseline: local main `37819c7cfe5646bf8243c6f2236086bb2b09b858`.
Implementation is isolated on `worktree/rndr-2-5d-solid-prism-demo`.
No main mutation, merge, push, deployment, new dependency or core API change.

## Actually run

* `cargo test -p rndr --example optics_lab --no-default-features --features parley -- --nocapture`:
  **41 passed, 0 failed, 4 intentionally ignored GPU tests**. Includes finite
  sides/caps, deterministic edge ties, misses, invalids, unit outward normals,
  arbitrary-XYZ Snell tangential momentum, Fresnel, critical/TIR, matched and
  nondispersive controls, two-axis response, planar scalar-reference parity,
  adaptive aperture coverage and texture packing, yaw/pitch/tab interactions.
* Same command with `-- --ignored --nocapture`: **all 4 real GPU tests passed**.
  Prism's eight 1×/2× frames plus existing Lens and Glass GPU regressions.
* `cargo build -p rndr --example optics_lab --no-default-features --features parley`:
  passed, normal native executable launched (not a custom test-only runner).
* Scoped strict Clippy `cargo clippy -p rndr --example optics_lab --no-default-features --features parley -- -D warnings`:
  passed. Existing Cargo manifest `redundant_homepage` warnings remain.
* `rustfmt --edition 2021 --check crates/rndr/examples/optics_lab.rs` and
  `git diff --check`: passed.
* Native CGEvent smoke, **1× 1100×740 Bgra8UnormSrgb**: default, anchored X drag
  to yaw +8.185°, Y drag to pitch +15°, D off, reset, all four tabs and return.
  Screenshots retained; probe confirms actual angles/dispersion. One immediate
  launch raced AppKit registration; same PID was subsequently exercised
  successfully. Script now waits boundedly for that PID's AppKit registration.
* Actual CLI exports: matched, slab, normals, Interface incidence 35°, Lens,
  Glass, and tilted nondispersive at 2× all succeeded.
* Direct image inspection: default, tilted, dispersion-off 1×/2× and native
  tilted captures. Fixed view is legible; projected fan meets its receiver;
  off control stays visibly bent and white. This is a shaded cutaway, not a
  photorealistic glass rendering.

## Numerical receiver proof

Coordinates are physical screen-local `(u=Y-280,v=Z)`, **not projected pixels**.

| nm | default (u,v) | yaw 0 / pitch +15° (u,v) |
|---|---|---|
| 420 | (345.598816, 0) | (368.869538, 20.203335) |
| 550 | (318.059449, 0) | (336.760551, 15.209038) |
| 680 | (305.929481, 0) | (322.940640, 13.193634) |

D off: all 131 wavelengths coincide at the respective 550 nm location. GPU
receiver centers read RGB `(255,255,255)` at both scales and both poses.
Incoming white reads `(230,231,231)` at 1×, `(245,245,246)` at 2× (AA sampling).
GPU 620/450 nm receiver probes verify red/blue ordering on both poses/scales.
For example tilted 2×: red `(255,124,41)`, blue `(36,45,243)`.

Finite-depth counterfactual: yaw=-0.7, pitch=-0.9 rad, n=1.64 crosses cap 4 → 3
and receives `(u≈0,v=-42.107115)`. Removing caps but retaining identical side
planes instead gives TIR/no screen hit. Untilting and moving the source to Z=71
misses the finite depth entirely and goes straight to `(u=0,v=71)`.

## Evidence location and inventory

This README is source-controlled; **PNGs and raw logs are deliberately not in
the source commit**. They remain reviewable in this retained isolated worktree:

```
/Users/theelevators/Library/Application Support/medousa/forge/worktrees/fbb77c0fa9c2/rndr-2-5d-solid-prism-demo/evidence/prism-solid/
```

* `{default,tilted,off,off-tilted}-{1,2}x.png`: eight deterministic GPU exports.
* `native-{default,drag,tilted,off,tabs}.png`: five actual window captures;
  window shadows/decorations are included, not logical-canvas sized.
* `cpu.log`, `gpu.log`, `build.log`, `clippy.log`, `cli.log`, `native.log`,
  `native-input.log`: raw outcomes; `cli-smoke.png` is the final CLI smoke frame.
* `SHA256SUMS.txt`: source-controlled hashes of this run's PNGs for exact review.

Reproduction commands, controls, geometry and full approximation discussion:
[`../../crates/rndr/examples/optics_lab/PRISM.md`](../../crates/rndr/examples/optics_lab/PRISM.md).

## Limits / unrun checks

First internal TIR stops; no secondary reflected escapes. Finite uniform square
input, approximate positive RGB sensitivities (not CIE), fixed display clipping,
illustrative mid-depth haze and opaque shaded cutaway faces. No perspective,
wave optics, absorption, polarization, environment refraction, full depth
renderer, or calibrated radiometry. Adaptive transition cells stop at depth 9;
unresolved cells are omitted, not exact polygon-clipped. High-angle transition
cost is not a frame-rate guarantee. Default/15° poses have 131 full-aperture
bundles; native CPU encode probes are not GPU timing/presentation benchmarks.

Not run: native Retina/2× window (2× **real GPU offscreen** exports were run),
UNORM fallback hardware certification, full-workspace/cross-platform suite,
release build, or exhaustive high-angle GPU performance certification. Owner
review/integration remains pending; worker verification is not owner acceptance.
