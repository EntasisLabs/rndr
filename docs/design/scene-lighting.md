# Scene lighting

Status: L1 implemented (light-driven key and contact shadows, `light::Elevation`, `Prop::Elevation`, glass height). L2 is delivered by L1's contact shadow. L3 implemented for glass (`light::Emissive`, glows as emitters, `light::Emitters`); spill onto plain surfaces is not. L4 implemented by hoisting, not by a backdrop copy (see L4). UI floating surfaces can opt into scene-lit shadows with `SurfaceLighting::Scene` (open question 2: authored stays the default for now).

## Why

Today each surface lights itself. Glass has a key light, a lit rim and a
cast shadow driven by its own elevation. Box shadows are authored offsets
that ignore the light. A glow lights nothing around it. The result is
convincing one element at a time and inconsistent across a screen: shadows
point different ways, a card lifted by a drag doesn't cast a longer shadow,
glass next to a glowing button doesn't pick up its colour, and glass inside a
blurred or faded group goes flat grey.

The goal is one light model for the whole scene, so depth reads the same way
everywhere. It is also the groundwork for physics-driven motion, where a
card's height should change its shadow continuously and for free.

## What exists

| Piece | Where | Today |
| --- | --- | --- |
| `LightEnvironment { direction, exposure }` | core resource, `optical_material.rs` | Shared by glass only: key light, rim, loss-driven cast shadow. |
| `OpticalMaterial::elevation` | core | Glass's height above its backdrop; drives its shadow reach. |
| `Shadows(Vec<Shadow>)` | core `decor.rs` | CSS-style: authored offset, blur, spread, colour. Clipped by the parent. |
| `Elevation` tokens | `rndr_ui` style | A fixed shadow pair per level (overlay, raised). |
| `fx::Glow` | core | A halo behind a node. Emits no light onto anything. |
| Offscreen groups | `rndr_render` | Blur, opacity, transform and filter layers bake their subtree offscreen. Glass in them has no backdrop. |

## Model

One scene light and one height per node:

- **Scene light.** `LightEnvironment` stays the single key light (direction
  and exposure) and gains an ambient term. Everything lit reads it: glass,
  shadows, contact shading and emissive spill.
- **Height.** A new core `Elevation(f32)` component is a node's height in
  points above the surface it sits on. Glass reads it (replacing the
  material's own `elevation` when present), shadows are derived from it, and
  `Prop::Elevation` animates it. UI `Elevation` tokens map onto heights, so
  existing components get the new shadows without code changes.
- **Opt-in.** Authored `Shadows` keep working exactly as now. Light-driven
  shadows apply only to nodes with an `Elevation`, so nothing changes for an
  app until it opts in.

## Phases

Each phase lands on its own with tests and captures.

### L1 — Light-driven shadows

A node with `Elevation` casts a shadow away from the light: offset
`-direction.xy * height * k`, blur and penumbra growing with height, opacity
falling with height. Two layers, as in nature: a soft key shadow and a tight
contact shadow under the edge. UI elevation tokens move onto this, so overlays,
cards and floating toolbars all agree.

- `Prop::Elevation` animates height: a dragged card lifts and its shadow
  lengthens and softens continuously. This is the hook physics needs.
- Rotating the light rotates every shadow at once.
- Cost: the same blurred-shadow path box shadows use today.

### L2 — Contact shading

Where an elevated node sits close to the surface under it, darken a thin
band along its edge (a cheap ambient-occlusion stand-in). Strength falls off
with height, so a resting card is grounded and a lifted one floats. Drawn as
part of the L1 shadow pair; no new pass.

### L3 — Emissive light

`fx::Glow` and a new `Emissive { color, intensity, radius }` become point
lights. Each frame the renderer collects up to 8, nearest-first, and uploads
them to the glass shader, which adds their tinted contribution to the rim and
key highlight. Glass beside a glowing button picks up its colour; a pulsing
glow pulses on nearby glass. A later step can spill emissive light onto plain
surfaces as an additive screen-space pass, behind a budget.

### L4 — Glass inside offscreen groups

Implemented differently from the first proposal. Groups are baked offscreen
before the root pass draws the scene behind them, so copying a backdrop
before the bake would copy nothing. Instead, paint hoists glass out of the
group: each glass op inside a group is drawn just before the group's layer,
in the scene behind it, with the group's opacity folded in and its geometry
mapped through the group's transform. Glass then refracts the real scene
inside fades, blurs, filters and moves, at no extra cost per frame.

Trade-offs: hoisted glass is not blurred or filtered with its group, and it
sits beneath the group's other content. Under a rotated or skewed group it
stays inside the layer as before, because the rounded glass surface cannot
follow rotation. A group node's *own* glass was already drawn outside its
layer and is unchanged.

## Behaviour and accessibility

- **Reduced transparency and high contrast:** decorative light turns off.
  Shadows become a single crisp edge; emissive spill and contact shading stop.
- **Reduced motion:** a pulsing emissive light holds still, as glow does now.
- **Determinism:** light is evaluated analytically per pixel, with no
  temporal accumulation, so captures and pixel tests stay exact.
- **Layout, hit testing and accessibility:** unchanged. Light is paint-only.

## Evidence

- **L1:** pixel tests that a shadow moves opposite the light, lengthens and
  softens with height, and that rotating the light rotates it; a
  `Prop::Elevation` test; captures of the same screen under three light
  directions.
- **L2:** a pixel test that a resting card darkens its edge band and a lifted
  one doesn't.
- **L3:** a pixel test that glass beside a coloured glow is tinted toward that
  colour, and not when the glow is off; a test of the 8-light budget.
- **L4:** a pixel test that glass inside a blurred group refracts its
  backdrop instead of going grey.
- **Performance:** frame cost measured before and after each phase on the
  glass mock and workspace examples, reported with the capture.

## Open questions

1. **Order.** The proposal is L1 → L2 → L3 → L4. If glass inside
   transitions matters more for the app right now, L4 can go first; it is
   independent of the others.
2. **Default heights for existing components.** Mapping the UI elevation
   tokens onto `Elevation` changes how today's overlays and cards look
   (consistent light direction instead of straight-down shadows). Ship that
   as the default, or behind a theme switch for one release?
3. **Point-light budget.** 8 per frame keeps the glass uniform small. Enough
   for the app's screens?
