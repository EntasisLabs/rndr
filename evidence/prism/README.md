# Prism milestone evidence

Baseline: `e3a3111f9778d541c7bfca53bcab8b731e6a4a4a`.
Branch: `worktree/rndr-white-beam-prism-demo`.

Model, interpretation, limitations and **exact reproduction commands**:
[`crates/rndr/examples/optics_lab/PRISM.md`](../../crates/rndr/examples/optics_lab/PRISM.md).

## Curated rendered evidence

- `default-1x.png`, `default-2x.png`: initial white source / solid prism / spectrum.
- `angle-1x.png`, `angle-2x.png`: physical prism rotation +8°, changed traced landing.
- `off-1x.png`, `off-2x.png`: dispersion off, glass bend retained, neutral white overlap.
- `native-default.png`, `native-drag.png`, `native-off.png`: real native Metal
  window screenshots with default, real mouse drag (+8.185°) and D-toggle states.
  Includes OS shadow/titlebar; the actual drawable is 1100×740 at 1×.

The six exports are produced by the deterministic GPU test. Native images are
from the real input script, not exports pasted into a window. No image editing.

## Checks

- `tests.log`: 33 ordinary CPU/interaction checks passed, 4 explicit GPU checks ignored.
- `gpu-tests.log`: all 4 GPU checks passed (Prism plus existing Lens/Glass checks).
- `build.log`: scoped example dev build.
- `clippy.log`: scoped strict Clippy, no code warnings/errors; existing manifest warnings.
- `native.log`: real effect format/scale/angle/dispersion and CPU encode probes.
- `native-smoke.log`: real window IDs/bounds and completed input/capture modes.
- `checks.log`: formatting and diff whitespace checks.
- `exports.log`: CLI regression exports including old controls and other tabs.

Source-white GPU center pixels were RGB(230,231,231) at 1× and (236,236,236) at 2×
(pixel-center sampling of the finite transverse profile explains intensity
variation). Default receiver: 620 nm y=590.505, 450 nm y=616.686 pt. At +8°:
y=573.333 and 593.014 pt. Dispersion off: both y=598.059, sampled RGB(255,255,255).
See logs for per-scale measured channels and independent scalar Snell agreement.

The screenshots are evidence of this example's cutaway optics presentation,
not photorealistic 3D glass or calibrated CIE/absolute radiometry. Native 2×,
non-Metal backends and the UNORM fallback were not independently exercised.
