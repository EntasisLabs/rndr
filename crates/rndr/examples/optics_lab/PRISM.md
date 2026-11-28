# White-beam prism milestone

This replaces the original Prism tab's 27 colored strokes, **not its optical
tracer**. `math.rs` remains the shared CPU intersection/Snell/Fresnel reference.
The rounded-pill experiment is deferred. No public API, renderer, dependency,
other lab implementation, or general-purpose material system changes.

## Run / interact / export

From the repository root, using the requested small **dev** profile:

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build -p rndr --example optics_lab --no-default-features --features parley
target/debug/examples/optics_lab
```

Prism is the initial tab. Drag horizontally anywhere below the toolbar to rotate
with a press-relative anchor (60 pt = 8.185°). **D** toggles material dispersion;
**I** matches glass to air; **S** switches to the existing parallel slab control;
**N** adds three diagnostic ray/normal probes; **R** resets Prism only. Tab keys
**1–4** and toolbar clicks retain the other labs and their state.

```sh
mkdir -p evidence/prism
for scale in 1 2; do
  target/debug/examples/optics_lab --png evidence/prism/default-${scale}x.png --scale "$scale"
  target/debug/examples/optics_lab --png evidence/prism/angle-${scale}x.png --angle 8 --scale "$scale"
  target/debug/examples/optics_lab --png evidence/prism/off-${scale}x.png --no-dispersion --scale "$scale"
done
# Existing control/other-mode exports remain usable:
target/debug/examples/optics_lab --png local-captures/prism-matched.png --matched
target/debug/examples/optics_lab --png local-captures/prism-slab.png --slab
target/debug/examples/optics_lab --png local-captures/prism-normals.png --normals
target/debug/examples/optics_lab --png local-captures/interface.png --bench --incidence 35
target/debug/examples/optics_lab --png local-captures/lens.png --lens
target/debug/examples/optics_lab --png local-captures/glass.png --glass
```

`--scale 1|2` is new; it changes the actual render target and device scale, not
PNG resizing. Other export arguments retain their existing meanings. Angle and
Prism material flags are export arguments; native controls remain keyboard/drag.
The fixed lab is 1100×740 logical points, with no responsive-layout claim.

## Optical model (explicit, not a named-glass fit)

Coordinates are logical scene points, x right/y down. Air n=1. The triangle is
the existing `shape(false, angle)`: apex `(420,130)`, lower vertices `(530,390)`
and `(310,390)` before rotation around `(420,280)`. It has a **45.864° apex**,
not an assumed 60° prism. The source emits horizontally from x=110, centered at
y=280, over a **6 pt finite aperture**, with normalized transverse coordinate
u∈[0,1] and irradiance profile `sin²(πu)` (zero outside). This is a geometrical,
collimated, incoherent beam, not a Gaussian-wave/diffraction simulation.

The existing illustrative Cauchy material is retained and explicitly defined:

```
n(λ) = 1.58 + 0.0120 / λ²       λ in micrometres
n(420 nm) = 1.648027211
n(550 nm) = 1.619669421
n(680 nm) = 1.605951557
```

These are **chosen flint-like model coefficients**, not sourced/certified Schott
or other measured glass data. Dispersion off evaluates this *same model* at
550 nm for **all** samples; it does not disable either refraction. Index match
sets n=1. Both controls therefore make independent falsifiable predictions.

131 equal-energy wavelengths span 420–680 nm at 2 nm intervals. Every wavelength
uses the existing nearest actual polygon-face intersection, then vector Snell
at entrance, another actual face intersection, and vector Snell at exit. There
is no screen-space wavelength offset, painted rainbow, fabricated fan angle,
or center-ray direction shared by all wavelengths.

The two aperture boundaries are independently traced. Within a region of
constant entry/exit faces the surfaces are planar, so interpolating between the
boundary rays is exact in geometrical optics. If the aperture straddles a vertex,
its face/end signatures recursively partition the aperture; unrelated exit faces
are **never joined into a fictitious optical plane**. The numerical recursion
limit omits at most 6/2¹⁸ pt of aperture per unresolved transition, plus a 10⁻⁶
relative boundary inset to select one-sided face limits. A diamond fixture
exercises this partition and checks aperture coverage. The standard ±0.7 rad
rotation sweep also checks finite coordinates and transmission power bounds.

Power is attenuated by the existing **exact unpolarized dielectric Fresnel**
transmittance at each traversed interface, not opacity chosen per color. TIR
produces no outgoing transmitted light. As in the original Prism tracer, it
**terminates at the first TIR**: internally reflected follow-on paths, reflected
entrance/exit branches and multiple-bounce escape are not visualized. The Glass
Bench's bounded multipath solver is unchanged. The screen is at x=900; rays not
escaping toward that plane do not illuminate it. At extreme rotations rays may
leave the viewport or TIR rather than manufacturing a rainbow on the screen.

## Source/display mapping and finite-beam integration

The intentionally simple, positive **display sensitivity basis** is documented
here rather than presented as colorimetry. It is not CIE observer data:

```
f_R(λ) = exp(-0.5 ((λ - 610)/38)²)
f_G(λ) = exp(-0.5 ((λ - 545)/32)²)
f_B(λ) = exp(-0.5 ((λ - 450)/25)²)       λ in nm
w_c(λ_i) = f_c(λ_i) / sum_j f_c(λ_j)
```

Thus an equal-energy source integrated over the sampled band has linear RGB
exactly `(1,1,1)` (tested to 2×10⁻⁶). This neutral-white calibration is fixed;
it is **not** refitted to rotation or the resulting spectrum. It deliberately
avoids negative RGB/gamut artifacts but is **not predictive spectral colorimetry**,
D65, a blackbody source, or a calibrated monitor simulation.

The GPU evaluates the finite raised-cosine footprint between the traced boundary
sections at each fragment and **adds all overlapping wavelength contributions in
linear RGB**. Profiles include the original-aperture/current-perpendicular-width
Jacobian. At the receiver the Jacobian is original-aperture/current-y-footprint,
so the oblique projected footprint carries its transmitted power, not a constant
brightness chosen for each rainbow position. Split aperture bundles use their
fraction of the source aperture and its *global* profile coordinate.

Visibility is separated deliberately:

* In air (and the cutaway glass interior), fixed illustrative side-scatter
  visibility multiplies the beam density by **0.85**. It makes the path visible
  without pretending that a beam is visible in clean air or solving a participating
  medium. It is **not** the received-light solution and does not deplete flux.
* The matte screen uses transmitted receiver irradiance at x=900 and a fixed
  exposure/albedo display gain **3.0**. Its shown thickness x=900–938 exposes the
  same y-footprint to the viewer; it is not an additional optical travel length.
* Background is added in linear light. The final fixed `[0,1]` clamp can clip
  highlights (notably the nondispersive white screen). There is no bloom,
  post-blur, adaptive exposure, or glow buffer. No absolute radiometric units
  or photometric accuracy are claimed.

On sRGB targets/backdrop views, wgpu performs texture decode and attachment
encode, so the shader works directly in linear light. On a non-sRGB UNORM
fallback the shader explicitly applies the standard piecewise sRGB decode and
encode **once** around the sum. This uses the existing effect facility only.
The tested native target was `Bgra8UnormSrgb`; the UNORM fallback is code-reviewed,
not separately platform-certified.

The smooth finite profile and one-device-pixel analytic boundary coverage replace
aliased hairline spectral strokes. Solid prism/source/screen edges use existing
RNDR vector MSAA. Evidence uses actual 1× and 2× targets. At the default screen,
2 nm sample spacing is much smaller than each finite spectral footprint, so the
integrated spectrum is continuous rather than a collection of colored lasers.

## Solid-object presentation versus optical cutaway

The front triangle/slab **is the traced optical cross-section**. A shaded back
silhouette translated `(23,-18)` pt, darker side faces and a restrained inset
bevel provide depth cues. The extrusion is decorative, not a perspective or 3D
optical solve. Beam endpoints always meet the *front* traced faces; the visible
interior path is a cutaway view. This is not a photorealistic environment-
refracting glass surface, 3D volumetric scattering, absorption, fluorescence,
polarization, diffraction, or a reusable RNDR glass material. The scene labels
explicitly call out cross-section, illustrative haze and receiver light.

## Verification / evidence

Run from the repository root with the environment above:

```sh
cargo test -p rndr --example optics_lab --no-default-features --features parley -- --nocapture
cargo test -p rndr --example optics_lab --no-default-features --features parley -- --ignored --nocapture
cargo clippy -p rndr --example optics_lab --no-default-features --features parley -- -D warnings
rustfmt --edition 2021 --check crates/rndr/examples/optics_lab.rs
git diff --check
```

Results: **33 passed**, 4 GPU tests intentionally ignored in the ordinary run;
**all 4 explicitly run GPU tests passed**, including the existing Lens live-
backdrop and Glass CPU/GPU/reference/foreground tests. The new GPU test renders
all six representative Prism frames and asserts neutral input white, ordered
red/blue receiver pixels at CPU-predicted y, and exact white overlap with
material dispersion disabled, at both scales. Its evidence path is anchored to
this repository, not the test process working directory. Scoped strict Clippy
passes; pre-existing Cargo manifest `redundant_homepage` warnings remain.

Independent scalar Snell reference: if i is the entrance incidence and A the
triangle apex, `r=asin(sin(i)/n)`, `e=asin(n*sin(A-r))`, deviation `i+e-A`.
All 131 vector traces agree within 10⁻¹² rad. Existing tests also cover the
30° interface angular reference, Fresnel conservation, critical angle/TIR,
matched straight-through transport and parallel-slab lateral displacement.

| λ (nm) | Default deviation | Default screen y (pt) |
|---|---:|---:|
| 420 | 38.459376215° | 625.598816 |
| 550 | 36.044279827° | 598.059449 |
| 680 | 34.934194790° | 585.929481 |

With dispersion off, **every wavelength hits y=598.059449**. With +8° rotation,
620/450 nm receiver centers move from 590.505/616.686 to 573.333/593.014 pt.
These are simulation outputs, not a translated/prepainted spectrum.

### Native Metal smoke

A native window was launched and exercised with actual CGEvent input and
window screenshots (Accessibility and Screen Recording permission required):

```sh
RNDR_PRISM_PROBE=1 target/debug/examples/optics_lab > evidence/prism/native.log 2>&1 &
PID=$!
for mode in default drag off tabs; do
  swift crates/rndr/examples/optics_lab/prism-smoke.swift "$PID" "$mode" "evidence/prism/native-${mode}.png"
done
kill "$PID"
```

The script activates/wakes the existing native runner, selects Prism, resets,
then performs a 60 pt drag, D toggle or visits all tabs and returns. Actual run
PID was 49893 (do not reuse it). Native scale was **1×**, target 1100×740,
`Bgra8UnormSrgb`; 2× evidence is offscreen **GPU** export, not a native Retina
window claim. Logs show drag changing rotation continuously through +8.185° and
D changing dispersion while leaving rotation zero. Screenshots visually verify
the dispersed moved pattern and white bent nondispersive result. The existing
native startup/wake issue is not changed or hidden by a renderer workaround.

Native CPU effect encoding after pipeline warmup was roughly **0.4–0.6 ms** on
this host. First pipeline compilation/encode was about **102 ms**. These probes
include CPU tracing/upload/encoding, **not GPU execution, present latency or a
frame-rate benchmark**. There is no timer/animated effect added. The shader
currently integrates all wavelengths per affected fragment; GPU performance is
not certified for other hardware or large scene layouts.

Curated screenshots and raw check/native logs are archived in
[`../../../../evidence/prism/`](../../../../evidence/prism/). The root evidence
folder normally ignores new runs; only this requested milestone's curated set
is explicitly archived. See that folder's README for the exact inventory.
No release build, workspace build, push, or integration into main was performed.
