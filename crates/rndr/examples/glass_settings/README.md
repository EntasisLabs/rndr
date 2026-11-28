# Glass settings — native RNDR example

**Current Sound-only optical pilot:** see [OPTICAL_PROOF.md](OPTICAL_PROOF.md)
for the shared lab equations, approximations, F6 in-place A/B, F7 index matching,
F8 glass-off caption isolation, fractional diagnostics and evidence boundaries.
Sound now uses a geometry-derived bevel and device-pixel silhouette coverage;
the other three widgets deliberately retain the original material. The single
proof surface is not the design limit.

A quiet, single-column Appearance page, composed from **the same example-local
configurable glass slider, toggle, compact player and notification card**. This
is not a System Settings clone, a Control Center implementation, a public widget
kit, or an optics benchmark. The surrounding settings surfaces are opaque and
restrained; the four preview widgets carry the expressive material.

## Run

From the repository root (Rust toolchain and a native graphics adapter required):

```sh
CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo run -p rndr \
  --example glass_settings --no-default-features --features parley,accesskit
```

The default is dark, blue accent, 55% glass strength and **paused** demo playback.
The viewport opens at 760×880 logical points; the page is 760×940, scrollable,
and supports shorter windows down to 760×520. Wider windows retain the readable
single-column measure; this is deliberately not a responsive mobile layout.
There are no downloaded assets, audio services, network requests or OS deliveries.
The landscape thumbnails, article color illustrations and album cover are original
procedural vector artwork. The article is real shaped text, not a raster texture.

Options can be combined:

```sh
# Light scene, strongest tint; still a live, interactive native window
cargo run -p rndr --example glass_settings --no-default-features \
  --features parley,accesskit -- --light --tinted

# Real GPU offscreen export, defaults to 2×, all 940 points of page
mkdir -p local-captures/glass-settings
cargo run -p rndr --example glass_settings --no-default-features \
  --features parley,accesskit -- --light --clear --scrolled \
  --capture local-captures/glass-settings/light-clear-scrolled.png
```

Flags: `--light`, `--clear`, `--tinted`, `--scrolled`, `--reduced-motion`,
`--scale-1` (exports only), `--capture PATH`, `--original`, `--index-matched`,
`--neutral-interface`, `--page-offset -0.25`, `--article-offset -178.25`. Diagnostic `--no-effect` disables
optics without changing widget state; `--no-foreground` removes the separate
widget foreground. A missing GPU is an error, not a silent visual-test skip. F6 toggles original /
optical in the same Sound position; F7 toggles matched / normal IOR; F8 toggles
all glass off / on. These do not reconstruct controls or reset state. With
`RNDR_SETTINGS_PROBE=1`, stdout/stderr reports the current mode on updates.

## Try it

- Light / Dark / Auto thumbnails apply to the shell **and** article/material.
  Auto follows RNDR's native system appearance resource; unknown appearance
  falls back to dark. Accent swatches recolor slider fills, switches, selection
  strokes and keyboard focus cues, and expose their selected state.
- The Clear–Tinted slider continuously adjusts Gaussian blur sigma (2.5–9pt),
  linear-light tint mix (34–68%). Original surfaces also vary edge displacement
  (3.8–2.2pt); Sound instead derives displacement from fixed bevel geometry and
  dielectric indices. It is not an opacity-only control. Clear retains more text texture; Tinted quiets detail.
- Sound is a reusable 0–100 slider. Drag beyond the control to clamp its value;
  arrows adjust by 1, Shift-arrows / Page Up / Down by 10, Home / End to bounds.
  Numeric accessibility actions use the same clamped/snapped state.
- Focus mode is a demo toggle, not the OS Focus setting. Click, Enter or Space
  activates it. Disabled, read-only and inherited visibility rules are honored.
- The compact player has labelled **demo** play/pause, previous/next and scrubbing.
  Three configurable titles loop through skips; previous wraps. Playback advances
  a local clock only, stops at the track's end and restarts from zero on replay.
  It does not play audio. Scrubbing is bounded to the configured duration and
  keyboard numeric values are seconds. Fractional clock progress is retained
  separately from the rounded numeric control value.
- Show notification / × trigger and dismiss local content only. Dismissed content
  and its semantic group are hidden, not just transparent. Keyboard dismissal
  returns focus to Show notification; the card has a named semantic group.
- Scroll or drag **exposed article space**, e.g. the narrow margin at x=65, to move
  the live text/illustrations beneath stationary glass. No automatic scrolling.
  Pointer drags on buttons/sliders are claimed through `PointerDragOwner` and do
  not turn into scrolling. The outer page also scrolls. Wheel input over a widget
  follows its native ancestry (outer page); wheel over exposed article scrolls
  the article. This nested-scroll policy is explicit, not a gesture-stealing
  global scroll handler.
- Tab / Shift-Tab use native focus order and focus reveal. Focus rings are drawn
  after the glass and shown for keyboard/accessibility modality, not permanently.
  Reduce motion combines the local toggle, CLI option and native system setting
  with OR semantics. All settings transitions are immediate; scenery never
  animates itself. An intentionally playing transport still advances its time.

## Component boundaries

All component, application and material code is confined to this example and its
sibling folder. The baseline already includes a supporting fix in `rndr_render/src/scene.rs`:
small axis-aligned glyphs resized from an atlas bucket now select the existing
linear sampler rather than dropping strokes through nearest sampling. Exact 1:1
pixel glyphs remain nearest; large/rotated outline policy is unchanged. This is a
private filter-choice correction with regression coverage, not a text refactor.
This pilot leaves Cargo manifests, lockfile, dependencies, RNDR public APIs, the
renderer and segmented control unchanged. Lens and Bench shader loading now
concatenate the same example-private `optical_interface.wgsl`; their interface
equations were moved unchanged, with their consumers regression-tested.

- `widgets.rs`: reusable state/config (`Material`, bounded `Slider`, `Toggle`,
  `Player`, `Notification`), native activation/numeric-access adapters and pointer
  capture. `GenericInteraction`, `ActivationHandler`, `KeyNavigation`,
  `SelectionAccess`, `NumericAccessSet`, `Scroll` and `PointerDragOwner` remain the
  authoritative RNDR mechanisms. No replacement global input loop.
- `components.rs`: `GlassSlider`, `GlassToggle`, `CompactPlayer`, `NotificationCard`.
  Each config owns its `GlassSurface` geometry and metadata; `mount` creates the
  native controls and `paint` consumes those exact controls/state. Relocation is
  config-driven, not a second hardcoded drawing. Slider/toggle labels, on/off
  detail, initial value, track metadata/duration, notice title/body/source, and
  surface position/size/radius can be customized. The current compact player
  face is intended for at least 316×152pt and a nonempty title list with a valid
  index and positive finite duration; it is not a general text-layout component.
- `glass_settings.rs`: page composition, application-owned state, transport clock,
  palette/selection publication, CLI and exporter. The page mounts exactly the
  four configs sent to the shared material renderer. The tuning slider is a plain
  instance of the same numeric input component in the quiet settings shell.
- `paint.rs`: original article/landscapes, quiet settings shell and foreground
  composition. Native bundled Parley typography is recommended. The no-feature
  fallback builds/tests and uses the toolkit's simpler bitmap text path.
- `gpu.rs` / `glass.wgsl`: example-local shared effect; four surfaces maximum in
  the current uniform block. Sound uses the shared Lens Snell / Bench Fresnel
  functions. The other three retain artistic displacement/rim. Neither path
  claims to reproduce Apple's material; see the optical proof for limitations.

A second slider, for example, can be mounted without copying its input or face:

```rust
let sound = components::GlassSlider {
    surface: widgets::GlassSurface::new(20.0, 30.0, 268.0, 108.0, 22.0),
    label: "Sound",
    initial: 35.0,
};
let control = sound.mount(world, parent);
// Add sound.surface to the material's surface list and call
// sound.paint(canvas, world, control, colors) in the foreground painter.
```

## Capture/render ordering and cost

1. Native layout and the two native scroll owners determine current coordinates.
2. The backdrop canvas paints the shell and clipped, scrolled article/illustrations.
3. **One `EffectSlot::with_backdrop()` capture** snapshots the already-rendered
   target. All four surfaces sample that same capture; none samples another glass
   widget or a foreground label. No redundant capture per widget.
4. A cached full-target `RGBA16Float` intermediate receives a horizontal Gaussian
   blur, scissored to the union of widget bounds plus 24pt sampling padding.
   A final pass samples it vertically. Sound applies shallow-bevel Snell/Fresnel,
   tint and premultiplied device-pixel silhouette coverage; the three original
   surfaces retain edge bend/tint/rim and hard silhouette discard. Both kernels are normalized,
   contiguous 41-tap kernels in logical points, bilinearly sampled. The soft rim
   belongs to the material, not the focus indicator.
5. The foreground canvas paints all text, album art, knobs, transport, switches
   and focus rings **after** the effect. There are no black label plaques.

The capture is still RNDR's full-target capture; the intermediate is also
full-target, about 8 bytes per physical pixel (plus toolkit capture/compositor
storage). Its texture and pipelines are reused across redraws and reallocated on
resize; small uniform/bind resources are currently created per draw. This is not
a minimal-region capture allocator, a separable-blur toolkit refactor or a
multi-widget performance benchmark. Scissoring limits shading work, not texture
allocation. Text/rim samples at the target boundary clamp; the example keeps its
surfaces away from article edges. Supported native scene formats are inherited
from RNDR; verification below was on macOS Metal, not every backend.

`EffectSlot.animated` is true **only while the demo player is playing**. Static
settings, toggles, article scrolling and material edits redraw on native input;
no recurring task or perpetual animation loop exists. Active playback updates
the scene/clock per requested frame; it is intentionally not a throttled audio
engine. Idle and reduced-motion probes are documented below. Actual 1× native
inspection exposed perforated small captions from rescaled nearest-sampled glyphs;
the narrow renderer fix above corrects that sampling policy. Captions also have a
12pt minimum and medium weight. The tuning slider has a fixed quiet inset so
moving its thumb does not perturb foreground layer bounds. Optical on/off
comparisons hold the entire UI state constant.

## Verification

Run from the repository root:

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo test -p rndr --example glass_settings --no-default-features --features parley,accesskit
cargo test -p rndr --example glass_settings --no-default-features
cargo test -p rndr --example glass_settings --no-default-features --features parley,accesskit \
  gpu_material -- --ignored --nocapture
cargo clippy -p rndr --example glass_settings --no-default-features --features parley,accesskit -- -D warnings
cargo test -p rndr_render --no-default-features --features parley --lib
cargo fmt --all --check
git diff --check

# Preserved neighboring examples
cargo test -p rndr --example glass_segmented --no-default-features --features parley,accesskit
cargo test -p rndr --example optics_lab --no-default-features --features parley,accesskit
# Add -- --ignored --nocapture to run their real-GPU acceptance tests.
```

Nine deterministic tests cover finite/clamped config, slider keys/drag/numeric
access, inherited control boundaries, article gesture ownership, toggle keys,
appearance/Auto/accent state, notification hiding/focus recovery, transport
fractional progress/idle-start/end/replay, reduced-motion OR semantics, idle
frame flags, proof-mode state preservation, bevel derivative/coverage math, and
mounting components at another origin. The explicit GPU test
checks light/dark at 1×/2×, Clear/Tinted differences, byte-identical outside pixels,
antialiased glyph coverage against an independently exported foreground mask
(alpha-aware linear-light composition, within four channel levels), capture
invariance when foreground is removed, actual scrolling backdrop changes and
whole-page optical alignment. It saves twelve review scenes under ignored
`local-captures/glass-settings/` and fails if no adapter is available.

For native macOS smoke, launch with `RNDR_SETTINGS_PROBE=1` and retain stdout/stderr:

```sh
RNDR_SETTINGS_PROBE=1 target/debug/examples/glass_settings > local-captures/glass-settings/native.log 2>&1 &
PID=$!
swift -module-cache-path target/swift-cache crates/rndr/examples/glass_settings/smoke.swift "$PID" focus
swift -module-cache-path target/swift-cache crates/rndr/examples/glass_settings/smoke.swift "$PID" click:160,384
swift -module-cache-path target/swift-cache crates/rndr/examples/glass_settings/smoke.swift "$PID" key:home,end,left
swift -module-cache-path target/swift-cache crates/rndr/examples/glass_settings/smoke.swift "$PID" drag:65,560,65,500
swift -module-cache-path target/swift-cache crates/rndr/examples/glass_settings/smoke.swift "$PID" capture:local-captures/glass-settings/native.png
```

The helper targets only the supplied process's window. It also accepts
`wheel:x,y,delta`, `drag:x,y,x,y`, `key:tab,shift-tab,space,enter,...` and window
capture paths. Input requires macOS Accessibility permission; captures may require
Screen Recording permission. Probe lines report every application update, state
and the animation flag. With playback paused, move the pointer away, wait for
native events to settle, then compare line counts across three seconds. Repeat
with Reduce motion on. Probe logging itself is opt-in, not a performance claim.

Actual OS preference switching, screen-reader certification, other platforms,
IME/touch/pen testing and multi-glass performance benchmarking are **not** covered.
No merge, push, deployment or system settings changes are part of this example.
