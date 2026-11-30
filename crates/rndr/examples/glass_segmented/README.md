# Glass segmented control — first material-on-a-control experiment

Standalone, fixed-size (960×600 logical points) settings-style A/B fixture.
Everything lives in this example; no public API, new dependency, Prism change,
or toolkit. Base: `efe331f8ddb375d22d918e07d941a386b6c1dfb1`.

## Run

From the repository root, the tested macOS native configuration is:

```sh
CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo run -p rndr \
  --example glass_segmented --no-default-features --features parley,accesskit
```

The ordinary `cargo run -p rndr --example glass_segmented` also selects the
facade's default features, including native appearance support. On Linux, retain
`appearance` (or defaults) to read portal animation preferences. Add
`-- --reduced-motion` for the explicit startup snap fallback. The on-screen
**Snap motion** button is always available and keyboard reachable. Its accessible
name includes the current explicit and system motion states.

- Each row selects its own Focus / Balanced / Vivid settings panel; use matching
  selections for A/B. The scenery is identical, translated between the two rows.
- Tab / Shift-Tab traverse one roving stop per selector and the two utility buttons.
  Left / Right and Home / End **focus** tabs; Enter or Space **select**.
  Space activates on release. Pointer activates on a matching left-button release.
- The amber ring means focus, the pale underline means selected, and the pale
  capsule rim tracks the animated pill. Selection is readable without refraction.
- **Change live scenery** deterministically updates stripes and rendered text
  without changing selection or pill position. Click repeatedly with the glass
  stationary to see it sample new pixels. Click another tab during travel to
  retarget; there is no scene playback timer.
- `--capture PATH` writes a 2× offscreen GPU PNG, without opening a window.
  Create the parent directory yourself. For example:

```sh
mkdir -p local-captures/glass-segmented
target/debug/examples/glass_segmented --reduced-motion \
  --capture local-captures/glass-segmented/cli-snap.png
```

## Rendering and input ownership

The backdrop Canvas paints actual RNDR stripes, lines and text. One existing
`EffectSlot::with_backdrop()` captures what has already been rendered **this
frame**, following the Lens / Glass Bench approach. The example-local WGSL clips
fragments to the pill's current capsule silhouette, intersects an aspheric
entrance profile, applies two Snell refractions (n=1.45, flat exit), and loads the
current backdrop texel at the displaced coordinate. Optical units are mm, at
0.25 mm/logical point; the exit-to-backdrop gap is 12 mm. The straight capsule
section is cylindrical, with radial endcaps. No frozen texture, moving painted
highlight, blur, caustics or time-varying shader seed is used.

A subsequent foreground Canvas paints stationary, opaque dark label plaques,
crisp text, selection underlines, pill rims and focus rings. None is in the
optical capture. Plaques deliberately trade some glass coverage for stable
high contrast over busy content. The plain row shares all these foreground and
interaction rules, replacing only the optical pill interior with a solid fill.

Both groups use existing `GenericInteraction`, `Tabs`, `ManualTabs`, `Tab`,
`ReleaseActivation` and real `TabRelation` / `TabPanel` entities, not a parallel
raw-input interpreter. Inactive semantic panels are excluded by core. The
example draws a one-line description for the selected settings panel.

The critically damped spring integrates analytically and preserves position and
velocity on retarget. A new target starts at input time: a large `Time.delta`
after idle cannot fast-forward a newly started animation. At 0.025-point /
0.25-point-per-second tolerance it snaps exactly to target and removes the
`EffectSlot.animated` request. Both rows share that one animation wake-up flag.
There is no timer or idle redraw loop. Input, scene content changes, system
appearance changes and window damage still invalidate on demand.

System `SystemAppearance.reduced_motion` and application `MotionSettings` are
ORed with the explicit snap option. Any reduced-motion source snaps both rows
immediately, including an in-flight animation; explicit off cannot override the
system. Existing platform support was inspected: macOS queries NSWorkspace and
AppKit accessibility notifications, Windows queries client-area animation,
Linux uses KDE/optional XDG portal data, and web uses the media query. Missing
platform support can report normal motion; the button/CLI is the fallback.

## Reproduce verification

The recorded runs use dev profile, no debug info, no incremental compilation.
Generated binaries are under ignored `target/`; evidence is under ignored
`local-captures/glass-segmented/`, never in the source commit.

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build -p rndr --example glass_segmented --no-default-features --features parley,accesskit
cargo test -p rndr --example glass_segmented --no-default-features --features parley,accesskit
cargo test -p rndr --example glass_segmented --no-default-features --features parley,accesskit -- --ignored --nocapture
cargo test -p rndr --example glass_segmented --no-default-features
cargo clippy -p rndr --example glass_segmented --no-default-features --features parley,accesskit -- -D warnings
cargo test -p rndr --example optics_lab --no-default-features --features parley
cargo test -p rndr --example optics_lab --no-default-features --features parley -- --ignored --nocapture
cargo fmt --all --check
git diff --check
```

Recorded outcomes:

| Check | Result |
| --- | --- |
| Example deterministic tests | 4 passed, with Parley/AccessKit and with no features |
| Example native GPU test | 1 passed; 12 scenes at 1×/2× |
| Unchanged Optics Lab | 41 deterministic and 4 GPU tests passed |
| Targeted strict Clippy / format / diff checks | Passed; existing Cargo manifest warnings remain |
| Native macOS AccessKit-enabled window | Pointer / keyboard / scenery / snap / settle smoke passed |

The GPU test renders a separate scenery-only reference and a complete
foreground-bearing no-effect reference. Negative pill height is a private
identity-reference mode; zero disables the effect, both for tests only.
Identity mode equals the full no-effect image byte-for-byte. Across two scenery
revisions and pill x=80, 203.25 (mid-slide), 608 at 1×/2×:

- **73,162** optical samples agree with independent f64 two-interface Snell
  calculations, within two channel values. Samples within 0.003 texel of a
  floating-point boundary are excluded rather than relaxing color tolerance.
- **23,224** checked samples differ from the unwarped scene.
- **16,814,752** pixels outside the exact capsule silhouette are byte-identical
  to the complete no-effect reference: no optical leakage.
- **106,628** foreground-plaque interior pixels (including labels) are
  byte-identical to the no-effect reference. Labels stay at fixed coordinates.
- A stationary pill is rendered against both revisions and must match each
  newly rendered backdrop, not an old capture. All 12 rendered scenes are saved.

Native smoke driver (macOS Accessibility permission required):

```sh
swiftc -module-cache-path target/swift-cache \
  crates/rndr/examples/glass_segmented/smoke.swift -o target/glass-segment-smoke
RNDR_SEGMENT_PROBE=1 target/debug/examples/glass_segmented \
  > local-captures/glass-segmented/native.log 2>&1 &
PID=$!
target/glass-segment-smoke "$PID" focus
target/glass-segment-smoke "$PID" key:tab,right,enter,end,space,home,enter,tab,right,enter,shift-tab
target/glass-segment-smoke "$PID" click:710,255  # glass Vivid
target/glass-segment-smoke "$PID" click:180,132  # scenery
target/glass-segment-smoke "$PID" click:500,132  # snap motion
target/glass-segment-smoke "$PID" click:445,255  # glass Balanced
# After settle, compare native.log line counts over a quiet interval.
kill "$PID"
```

Final native evidence: `final-native.log`, `final-smoke.log`,
`final-native-window.png`, `final-idle.log`. Normal-motion update count remained
**107 → 107 over 3 seconds**; explicit snap remained **111 → 111 over 3 seconds**.
Selection snapped from x=608 to x=344 with `active=false reduced=true` on its
selection update. Scenery revision changed while x/selection stayed fixed.
The smoke sequence also retargeted selections faster than spring settlement.

GPU evidence: `gpu.log`, `glass-{1,2}x-r{0,1}-x*.png`, `base-{1,2}x.png`.
Other logs: `tests.log`, `no-features.log`, `build.log`, `clippy.log`, `fmt.log`,
`optics-tests.log`, `optics-gpu.log`. Evidence is local to this isolated checkout;
retain/copy it separately from the source commit for review.

## Limits / deliberately not claimed

- Native smoke was macOS only. System reduced motion was injected in deterministic
  tests; changing the user's real OS preference was not automated. The explicit
  native fallback was tested. VoiceOver/other screen-reader certification was
  not performed; core tab/panel relations and focus/activation were tested and
  the native build includes AccessKit. Windows/Linux/web native behavior was not run.
- Pixel evidence is offscreen real GPU rendering at 1×/2×; the native screenshot
  is separate evidence, not a claim of native performance at every scale.
- No full-workspace / all-platform / all-feature matrix or multi-glass cost
  benchmark was run. This is a single-surface, full-window capture prototype,
  not a performance budget or optimized reusable widget. Nearest-texel sampling
  follows the Lens approach and can reveal individual pixels at 1×.
- The scene is an intentionally busy synthetic settings fixture, not an OS
  settings integration. It is fixed-size and uses fixed-size text; responsive
  layout, text scaling and production localization remain out of scope.
- This is ready for sealed review, not principal acceptance or integration.
  No push, merge, deployment or approval is part of this change.
