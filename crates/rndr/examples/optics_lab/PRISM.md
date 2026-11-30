# Finite solid Prism / 2.5D bench

The default Prism tab now traces a **finite triangular solid**, replacing the
illustrative extrusion in local baseline `37819c7`. This is an example-local
optics demo, not a general-purpose 3D renderer. Interface, Lens and Glass Bench
keep their own implementations. No dependencies or public/core APIs changed.

## Run, controls and deterministic exports

```sh
cargo run -p rndr --example optics_lab --no-default-features --features parley
```

* Drag below the toolbar: X changes bench yaw (world Z, 420 pt/radian); Y changes
  out-of-plane pitch (world Y, 300 pt/radian). The prism rotates about
  `(420,280,0)`; camera, light and screen **never move**. Limits: yaw ±0.7 rad,
  pitch ±0.9 rad. A press-relative anchor avoids snapping; release settles.
* **D** toggles dispersion, not glass bending. **I** index matches glass to air.
  **S** selects a finite rectangular slab. **N** shows actual 3D face normals.
  **R** resets only Prism. Keys **1–4** / toolbar select the four benches.
* The HUD reports the 550 nm center ray in two **screen-local** axes, not pixels.

```sh
cargo build -p rndr --example optics_lab --no-default-features --features parley
mkdir -p evidence/prism-solid
for scale in 1 2; do
  target/debug/examples/optics_lab --png evidence/prism-solid/default-${scale}x.png --scale "$scale"
  target/debug/examples/optics_lab --png evidence/prism-solid/tilted-${scale}x.png --pitch 15 --scale "$scale"
  target/debug/examples/optics_lab --png evidence/prism-solid/off-${scale}x.png --no-dispersion --scale "$scale"
  target/debug/examples/optics_lab --png evidence/prism-solid/off-tilted-${scale}x.png --pitch 15 --no-dispersion --scale "$scale"
done
```

These are deterministic scene inputs, not byte-identical PNG guarantees across
GPU/font platforms. `--scale 1|2` changes the actual device/render scale, not PNG
resizing. `--angle` remains yaw in degrees; `--pitch` adds out-of-plane degrees.
Nonfinite angles are rejected, finite angles clamped to the native limits.
Export-only arguments keep their prior convention (use native controls in the
window). Existing `--matched`, `--slab`, `--normals`, `--bench --incidence 35`,
`--lens` and `--glass` exports remain supported. Old 2D math/reference diagnostics
are retained as CPU tests, not the default visual/transport implementation.

## One scene, finite geometry

World coordinates are logical bench points: X right, Y down, Z depth. Before
rotation the triangle has vertices `(420,130)`, `(530,390)`, `(310,390)` and
extends over **Z=-70..70**. Its apex is 45.864°, not 60°. All three rectangular
side faces and both triangular caps are actual optical boundaries. Slab uses
its existing rectangular cross-section extruded over the same finite depth.
Yaw is applied first, then pitch. Outward normals are cross products of actual
transformed face edges, checked against the interior. `solid.rs` owns these
private geometry/optical operations.

The fixed three-quarter **parallel/oblique** projection is

```
px = 70 + .88 X - .45 Z
py = 100 + .86 Y - .13 X - .36 Z
```

This is intentionally not perspective. Source housing/aperture, visible solid
faces, traced path sections, diagnostic normals and receiver all use this same
map. Faces are culled toward the fixed projection direction and shaded by a
fixed world light. There is no decorative offset back triangle or fake vertical
motion. Beam haze is a cutaway overlay, not depth-tested volumetric rendering.

The fixed collimated input is +X from X=110, centered at `(Y=280,Z=0)`, over a
**finite uniform 6×6 square aperture**. The actual receiver is the finite plane
`X=900, Y=210..700, Z=-170..170`. Its orthonormal local axes are
`u=Y-280`, `v=Z`; these are world distances. The labels/axis marker and receiver
mask project that plane, not a side-view stripe or a second travel distance.

## Intersection and optics

A ray intersects candidate face planes and accepts only points inside **all**
convex-solid half spaces. The nearest strictly forward hit wins; ties within
1e-8 use stable face-index order. Coplanar/parallel rays do not cross that face.
Shared edges/vertices have a deterministic numerical face choice, not a claim
about microscopic edge optics. Zero/nonfinite directions are rejected. No
position nudges alter the optical endpoints; positive distance and skipping the
previous face prevent self-hits. The launched-beam trace expects an outside
origin; an inside-origin attempt to treat an exit as entry is invalid.

Each wavelength uses vector Snell with the actual entry outward normal and the
negated exit outward normal. Exact unpolarized Fresnel **power** transmission is
applied at both interfaces. Invalid inputs produce no received light. A miss
travels straight to the receiver if it intersects the finite forward plane.
Escapes away from / outside that plane have no receiver contribution.

**First-TIR stop:** a negative Snell radicand is TIR, with zero outgoing
transmitted power; the path ends at that internal face. No internal reflected
follow-on branches, secondary escapes or entrance reflection rays are solved.
The separate Glass Bench multipath solver is unchanged.

Illustrative Cauchy glass (not certified named-glass data):

```
n(lambda) = 1.58 + 0.0120 / lambda²       lambda in micrometres
n(420)=1.648027211; n(550)=1.619669421; n(680)=1.605951557
```

Dispersion off evaluates **n(550)** for all wavelengths, retaining both bends.
Index matching independently sets n=1. The CPU tests compare the zero-pitch
3D result against the scalar Snell/old polygon reference across all 131 samples.

## Finite beam / continuous screen integration

131 equal-energy wavelengths at 2 nm spacing span 420–680 nm. Display weights
are positive Gaussian sensitivities, **not CIE spectral colorimetry**:

```
f_R = exp(-.5 ((lambda_nm-610)/38)²)
f_G = exp(-.5 ((lambda_nm-545)/32)²)
f_B = exp(-.5 ((lambda_nm-450)/25)²)
w_c(i) = f_c(i) / sum_j f_c(j)
```

Thus the source integral is linear RGB `(1,1,1)` to roundoff. This calibration
is fixed, never fitted to pose/receiver position. D makes all wavelength
footprints coincide; Fresnel transmission then also coincides, yielding an
essentially white **still-bent** output.

Four aperture-cell corners and center are traced independently. With constant
entry/exit face sequence, parallel input and planar Snell give an affine mapping
of each finite cell. Face/TIR/miss/receiver transitions recursively subdivide
both aperture axes to depth 9. Unresolved cells are omitted rather than bridging
unrelated faces; finest source-cell side is 6/512=0.011719 pt. Coverage tests
check ≥97% source area for representative transition fixtures. This is bounded
adaptive geometric sampling, **not exact polygon clipping at transitions**.
Default and 15° demo poses have a single full-aperture cell per wavelength.

The GPU inverts each projected receiver parallelogram and sums every overlapping
wavelength **in linear light**. Each contribution uses transmitted power times
**source-cell area / real screen-local cell area**, with a fixed exposure gain
3.0. Receiver irradiance is therefore determined before projection; projection
only places its footprint. One-device-pixel analytic edge coverage stabilizes
1×/2× rendering. 2 nm spacing is much smaller than the finite footprints, making
the sum continuous rather than painted spectral stripes.

The path overlay is deliberately different: a raised-cosine ribbon through the
projected cell mid-depth sections, fixed haze gain .85. It illustrates the
actual traced paths but is not a participating-medium solve, a volumetric beam
cross-section, or receiver irradiance. It does not deplete power. Solid faces
are an opaque shaded cutaway, not environment-refracting glass surfaces.

sRGB texture/attachment conversion handles decode/encode on native sRGB targets;
UNORM fallback applies the piecewise sRGB transfer explicitly once. Background
is added in linear light. Fixed [0,1] display clipping can saturate highlights,
especially the white control. No adaptive exposure, blur, bloom, arbitrary
spectral displacement, calibrated radiometry, absorption, polarization,
diffraction, fluorescence, photorealistic reflection or general 3D scene API is
claimed. High-angle face transitions can cost more CPU/GPU than default poses.

## Falsifiable screen-local response and finite-depth counterfactual

All below are center rays, yaw=0, dispersion on. Coordinates are **(u,v)**:

| wavelength | default | pitch +15° |
|---|---|---|
| 420 nm | (345.598816, 0) | (368.869538, 20.203335) |
| 550 nm | (318.059449, 0) | (336.760551, 15.209038) |
| 680 nm | (305.929481, 0) | (322.940640, 13.193634) |

D collapses all wavelengths to the respective 550 nm location. Violet bends
farther than red; tilt changes **both actual receiver axes**, not just pixels.

At yaw=-0.7, pitch=-0.9 rad, n=1.64, the center ray crosses **cap 4 → cap 3**
and reaches `(u≈0,v=-42.107115)`. Removing the caps while retaining the same
transformed side planes (infinite-depth counterfactual) instead gives **TIR and
no receiver hit**. Also, the untilted source at Z=71 misses the depth-70 solid
entirely and reaches `(u=0,v=71)` undeviated, whereas Z=0 hits a side face.
These are tests of finite optical geometry, not presentation depth cues.

## Checks and evidence

```sh
cargo test -p rndr --example optics_lab --no-default-features --features parley -- --nocapture
cargo test -p rndr --example optics_lab --no-default-features --features parley -- --ignored --nocapture
cargo clippy -p rndr --example optics_lab --no-default-features --features parley -- -D warnings
rustfmt --edition 2021 --check crates/rndr/examples/optics_lab.rs
git diff --check
```

The ignored tests run real native GPU export, not a mock shader. The Prism GPU
test saves default, 15° tilt, dispersion off, and tilted-off at **1× and 2×**,
checking neutral finite input, wavelength-ordered receiver pixels at CPU-predicted
positions, and white overlap. Existing Lens and Glass GPU regressions also run.

Native window smoke (requires Accessibility / Screen Recording permission):

```sh
RNDR_PRISM_PROBE=1 target/debug/examples/optics_lab > evidence/prism-solid/native.log 2>&1 &
PID=$!
for mode in default drag tilted off tabs; do
  swift crates/rndr/examples/optics_lab/prism-smoke.swift "$PID" "$mode" "evidence/prism-solid/native-${mode}.png"
done
kill "$PID"
```

The script sends real anchored X/Y drags, D, reset and tab selections. Probe
output records actual angles/dispersion and target format/scale. Native 2× is
not implied by 2× offscreen exports. See
[`../../../../evidence/prism-solid/README.md`](../../../../evidence/prism-solid/README.md)
for actual checks, gaps, raw logs and capture inventory. Generated PNGs/logs stay
in that ignored worktree evidence directory, not in the source commit.
