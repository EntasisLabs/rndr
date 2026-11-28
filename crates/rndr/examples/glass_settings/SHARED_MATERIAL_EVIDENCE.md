# Shared optical material — acceptance evidence

## Review identity and scope

Baseline verified **before edits**: clean isolated branch at
`805375611f3444402316edbd7507a71758a07fbd`; baseline Settings suite: **9 passed,
5 GPU checks intentionally ignored** (`baseline.log`). Both requested vault notes
were available and retrieved. The current request supersedes their older status.
No dependencies, Cargo manifests/lock, specialized Prism/Lens/Glass implementation,
or renderer capture/paint-order mechanism changed. No push, publishing, deployment,
main-branch modification, merge or owner approval was performed.

Branch: `worktree/rndr-shared-optical-materials-continuity-and-interaction`.
The final exact commit is returned to the owner and bound by ignored
`local-captures/shared-material/manifest.json` after commit, avoiding a recursive
source/commit hash. Source files plus this summary and a concise SHA manifest are
committed; raw logs, PNGs, target artifacts and executable helpers stay ignored.

Delivered architecture and run controls: [README.md](README.md). Material resides
in reusable `rndr_core` / `rndr_render` APIs, not an example shader per widget.
Settings retains one optical slot for all four widgets. The Lab imports the same
renderer API, with no second implementation. One material is shared per explicit
bounded group (at most 16 participants); membership does not merge native nodes.

## Automated checks actually run

Environment: macOS / Apple M4, offline existing dependencies, unoptimized debug
build, `CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`. Counts are not summed across
repeat feature configurations to inflate a unique-test total.

| Check | Result | Final log |
| --- | --- | --- |
| Core, GPU-free, no default features | **885 passed**, 8 existing ignored, 104 test suites | `core-final.log` |
| Settings + Lab, Parley/AccessKit | **11 passed**, 7 GPU checks deliberately ignored | `cpu-acceptance.log` |
| Same Settings + Lab without features | **11 passed**, 7 GPU checks deliberately ignored | `no-features.log` |
| Explicit real-GPU material acceptance | **7 passed**, none ignored (6 Settings + 1 grouping) | `gpu-acceptance.log` |
| Renderer effect pixels + scene/export regression | **10 passed** (4 effect + 6 scene) | `renderer-final.log` |
| Unchanged specialized Optics Lab CPU/interaction | **41 passed**, 4 GPU deliberately ignored | `optics-cpu.log` |
| Unchanged specialized Optics Lab explicit real GPU | **4 passed** (including Prism, Lens, Glass) | `optics-gpu.log` |
| Normal example builds | passed | `build-final.log` |
| Scoped strict Clippy | passed, `-D warnings` | `clippy-final.log` |
| Workspace rustfmt + diff whitespace checks | passed | `format.log`, `diff-check.log` |

Existing Cargo manifest warnings remain; no blanket lint suppression was added.

### Optical and foreground acceptance details

- **24 direct production-WGSL math cases**, not an illustrative reimplementation:
  finite unit entrance normals; normal and oblique incidence; matched zero bend/
  reflection; reciprocal interfaces; first TIR with unit reflected direction and
  zero transmission; thickness/path response; extreme bounded profiles;
  linear-light Beer–Lambert compared with an independent f64 exponential including
  zero absorption, zero path length and the 128pt path cap.
- Production geometry/transport at 1×/2×: a representative bevel bends by
  **3.7535839px → 7.5071678px**, with reflection **0.0798173**; flat interior has
  zero lateral bend and reflection **0.0784**. Matched IOR gives exact zero
  interface bend/reflection at the same locations.
- **28,576,000** matched/bypass pixels identical. **23,242,240** A/B pixels outside
  all declared participant regions unchanged. **4,966,693** normal-versus-matched
  participant pixels differ. Sixteen fractional scenes repeat exactly when still.
- Moving contour: **68,672** contour pixels and **6,336** fractional-coverage pixels,
  sixteen phases at 1×/2×. Analytic coverage replaces a binary silhouette.
- Independent foreground: **104,704** actual caption samples byte-identical with
  glass off/on across four fractional placements × light/dark × 1×/2×. Additional
  original material acceptance checked **14,008** independently composited sharp
  label pixels and **11,121,920** outside pixels; tuning changed **1,257,552** pixels.
- Shared-light movement visibly changes **every widget**, asserted individually
  at both scales, without changing outside pixels. Frosted acrylic differs from
  glass through the same code; zero absorption changes transport as expected;
  opaque fallback is byte-identical despite changing material and light.
- Grouping: five joining phases at 1×/2×; separated gap becomes a bridge; a
  52-logical-pixel interior cross-section has at most one channel-value deviation
  (no internal join rim); separation restores the first image exactly.
- CPU checks cover rounded geometry validation, bounded finite normalized normals,
  compact smooth-union continuity, Beer–Lambert monotonicity/identity, damping and
  exact pulse settlement, reduced-motion suppression, independent selections,
  unique semantics/focus nodes, and native/material geometry alignment under an
  injected system reduced-motion setting.
- Existing capture order, child foreground, faded groups and scene clip/export
  regressions remain gates. New submit-only diagnostic regression preserves the
  backdrop inversion + independent green foreground before/after target reuse,
  target resizing and a later ordinary capture. It does not change capture order.

## Native checks actually exercised

Native window events were sent with the existing macOS CGEvent helper, expanded
only to cover the new function-key controls. Settings trace confirms:
Sound pointer + Right/End/Home/Right (**68 → 1**, then **43** by pointer), Focus
**true → false**, playback starts then stops (**42.00 → 43.09s**), notification
**visible → dismissed**, dark → light, acrylic preset, moved light and opaque
fallback. The explicit reduced-motion switch was exercised.

Lab: Tab/Enter then Tab/Space activated the two separate nodes (**[true,true]**).
Both move to the joined pose and settle; reduced motion snaps back to separate.
The joined native probe ends with one scratch, one uniform and one cached pipeline
set, reused over the active transition; no continuous idle requests remain.

Quiet intervals, measured from **new update log lines**, not just a boolean:

- Settings normal stopped: **49 → 49 over 3 seconds**.
- Settings reduced motion: **53 → 53 over 3 seconds**.
- Final shared-library Lab normal joined: **53 → 53 over 3 seconds**.
- Final shared-library Lab reduced separated: **55 → 55 over 3 seconds**.

Native traces: `native-settings.log`, `native-settings-idle.log`,
`native-lab-final.log`, `native-lab-final-idle.log`. Representative window captures:
`native-settings-default.png`, `native-settings-light-acrylic.png`,
`native-settings-opaque.png`, `native-lab-final-joined.png`.
Direct image-view requests were made for retained captures; aesthetic/owner visual
sign-off is **not asserted** and is not a code-completion blocker.

Native events establish this macOS window path, not screen-reader certification,
all platform behavior or native Retina/2× certification. Real offscreen 1×/2×
checks are distinct automated GPU evidence. System reduced-motion behavior was
injected in tests; actual OS preference toggling was not certified. Reduced
transparency is an explicit application fallback because core currently exposes
no OS reduced-transparency preference.

## Cost probe: no ordinary readback

`benchmark-final.log`: Apple M4; **60 warmup + 240 measured frames per row**, reused
submit-only target; **4,800 total submissions**, no pixel readback. Queue completion
is drained outside timed samples in bounded batches. p50/p95 are **CPU encode +
submit milliseconds**, possibly including driver backpressure—not GPU timestamps,
GPU execution duration, native presentation latency or a frame-budget guarantee.
GPU timestamps were not collected; this is not a claim that hardware lacks them.

Copy/byte numbers below are **derived**, not renderer instrumentation: one explicit
full-target backdrop copy per shown shared slot, RGBA8 at 760×940 logical points.
They exclude resolves, filter traffic, staging/uniform copies and allocation
policy. At zero participants there is no shown effect and no backdrop copy.
`OpticalResourceStats` records actual active effect invocations and allocations;
its `draws` is not the number of individual GPU draw commands.

| Scale | Coverage fixture | Participants | CPU p50 ms | CPU p95 ms | Derived backdrop copies/frame | Derived copied bytes/frame | Actual horizontal scissor pixels/frame |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1× | sparse | 0 | 0.3354 | 0.3664 | 0 | 0 | 0 |
| 1× | sparse | 1 | 0.5830 | 0.6403 | 1 | 2857600 | 46200 |
| 1× | sparse | 4 | 0.5952 | 0.6373 | 1 | 2857600 | 159600 |
| 1× | sparse | 16 | 0.5906 | 0.6906 | 1 | 2857600 | 638400 |
| 1× | clustered | 0 | 0.3317 | 0.3468 | 0 | 0 | 0 |
| 1× | clustered | 1 | 0.5973 | 0.6348 | 1 | 2857600 | 119000 |
| 1× | clustered | 4 | 0.5991 | 0.6196 | 1 | 2857600 | 241400 |
| 1× | clustered | 16 | 0.5856 | 0.6658 | 1 | 2857600 | 539600 |
| 2× | sparse | 0 | 0.3338 | 0.3453 | 0 | 0 | 0 |
| 2× | sparse | 1 | 0.5873 | 0.6339 | 1 | 11430400 | 184800 |
| 2× | sparse | 4 | 0.5919 | 0.8074 | 1 | 11430400 | 638400 |
| 2× | sparse | 16 | 0.5932 | 1.0073 | 1 | 11430400 | 2553600 |
| 2× | clustered | 0 | 0.3336 | 0.3832 | 0 | 0 | 0 |
| 2× | clustered | 1 | 0.5992 | 0.7368 | 1 | 11430400 | 476000 |
| 2× | clustered | 4 | 0.5940 | 0.8809 | 1 | 11430400 | 965600 |
| 2× | clustered | 16 | 0.5833 | 0.9400 | 1 | 11430400 | 2158400 |

Across every nonzero row, measured steady-state actual effect invocations were
240, scratch reuse 240, and scratch/uniform/pipeline-set creates **0** after warmup.
The retained full-target RGBA16F intermediate is **5,715,200 bytes at 1×** and
**22,860,800 bytes at 2×** (derived allocation size); two bind groups and ordinary
renderer capture/staging resources still occur per draw. Scissoring reduces
horizontal work, not full-target allocation. CPU times do not establish constant
GPU cost as participant count/coverage grows. No evidence justified changing the
renderer capture mechanism, so it was left intact. Settings still has one slot.

## Reproduce from this checkout

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo test --offline -p rndr_core --no-default-features
cargo test --offline -p rndr --example glass_settings --example optical_material_lab \
  --no-default-features --features parley,accesskit
cargo test --offline -p rndr --example glass_settings --example optical_material_lab \
  --no-default-features --features parley,accesskit -- --ignored --nocapture
cargo test --offline -p rndr --example glass_settings --example optical_material_lab --no-default-features
cargo test --offline -p rndr_render --no-default-features --features parley \
  --test effect_pixels --test export_scene
cargo test --offline -p rndr --example optics_lab --no-default-features --features parley
cargo test --offline -p rndr --example optics_lab --no-default-features --features parley -- --ignored
cargo run --offline -p rndr --example glass_settings --no-default-features \
  --features parley,accesskit -- --benchmark
cargo clippy --offline -p rndr --example glass_settings --example optical_material_lab \
  --no-default-features --features parley,accesskit -- -D warnings
cargo fmt --all -- --check
git diff --check
```

Build and native helper, saving output inside the checkout:

```sh
mkdir -p local-captures/shared-material
cargo build --offline -p rndr --example glass_settings --example optical_material_lab \
  --no-default-features --features parley,accesskit
swiftc -module-cache-path target/swift-cache \
  crates/rndr/examples/glass_settings/smoke.swift -o target/shared-material-smoke
RNDR_LAB_PROBE=1 target/debug/examples/optical_material_lab > local-captures/shared-material/recheck-native.log 2>&1 &
PID=$!
target/shared-material-smoke "$PID" focus
target/shared-material-smoke "$PID" key:tab,enter,tab,space,f2
sleep 2
target/shared-material-smoke "$PID" capture:local-captures/shared-material/recheck-native.png
wc -l local-captures/shared-material/recheck-native.log
sleep 3
wc -l local-captures/shared-material/recheck-native.log
target/shared-material-smoke "$PID" key:f3,f2
```

Native coordinates in the helper are window-content logical points. Captures require
macOS capture permission; keyboard/pointer injection requires its usual permissions.
Final stopped applications were launched for this undertaking only.

## Evidence and limits

Final selected raw logs/captures are covered by
[SHARED_MATERIAL_SHA256SUMS.txt](SHARED_MATERIAL_SHA256SUMS.txt), paths relative to
the repository root. Verify with `shasum -a 256 -c` from that root. The ignored
post-commit `manifest.json` binds the exact final commit, current source digests,
selected evidence digests and deleted pilot paths. Older exploratory logs are
retained locally for honesty; e.g. the initial added transport harness used a
wrong helper name, and an added renderer test initially expected blue from an
inverting backdrop fixture. These were test-harness errors, fixed and superseded
by the passing **final** logs above, not unreported product failures.

Bounded analytical 2.5D: parabolic entrance + planar exit, first-TIR termination,
ordered compact smooth union and one material/light environment per explicit
group. Roughness uses bounded filtering and broadens the studio source; it is not
volumetric scattering or an internal multi-bounce ray tree. No general 3D/fluid
engine, dynamic sidewalls, automatic topology, arbitrary unbounded participant
counts, universal theme contrast proof, cross-platform/all-feature/full-workspace
matrix, native Retina/2×, UNORM hardware certification, VoiceOver certification
or GPU/native performance certification is claimed. Fixed-size example composition
is retained; reusable material/geometry APIs are provided without moving native
layout/input/focus ownership into material. Owner review/apply remains pending.
