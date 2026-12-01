# Physics groundwork

Status: P1 implemented (`physics::Draggable`, `project`, `rubber_band`, snap events, keyboard and `NumericAccess`). Open questions settled as proposed: it lives in `rndr_core::physics`; the whole entity drags by default with a 4-point slop and an optional handle; nested scroll handoff is left to a later sheet component. P2 implemented (`physics::Body`, `Walls`, `impulse`, `BodyHit`, `BodySettled`); a draggable body coasts on release. Nested scroll handoff is implemented (`Draggable::scroll_handoff`) and used by `rndr_ui::sheet::Sheet`; pane dividers rest on detents. P3 implemented for circles and rectangles (`physics::Collider`, `BodyContact`): positional separation and a normal impulse by mass and restitution, sub-stepped at 4 ms; no friction between bodies, rotation or broad phase yet (all pairs under one parent, sized for tens of bodies). Forces implemented: `Gravity` and `Tether` (spring or rope to a point or an entity), stepped at 4 ms; bodies sleep when slow and held up by a wall or another solid, so they stack.

## Why

rndr can now move things well: springs that keep their velocity when
retargeted, keyframes, sequences, a release-velocity estimate, and a height
(`light::Elevation`) whose shadow follows the scene light. What it can't do yet
is decide **where a thrown thing comes to rest**. Today every app that wants a
sheet that snaps open, a drawer that flicks shut, a card you can toss aside, or
a divider that lands on a detent writes the same glue: track the pointer,
measure velocity, guess a target, clamp it, spring there, and lift the shadow
while held. Scrolling already has this logic (fling, deceleration,
rubber-banding, bounce) but it is private to scroll ports.

The goal is a small, deterministic physics layer that sits on top of the
motion runtime and answers "where does this land, and how does it get there".
It is groundwork for heavier physics later (bodies that collide, constraints),
not a general rigid-body engine.

## What exists

| Piece | Where | What it gives us |
| --- | --- | --- |
| Springs, tweens, `Anim::velocity` | `motion::curve`, `motion::track` | A lane moves to a target carrying a start velocity; retargeting keeps position and velocity. |
| `Prop::X` / `Prop::Y` / `Prop::Elevation` | `motion` | Offsets from layout position and height; written to `Transform` and `light::Elevation`. |
| `VelocityTracker` | `motion::velocity` | Least-squares release velocity, zero after a 40 ms pause. |
| Fling and rubber band | `motion::scroll` (private) | UIKit deceleration (`rate` per ms), `rubber_band(over, dim)`, a bounce spring at edges. |
| `motion::sequence` | `motion::sequence` | Phases that start when the previous one settles. |
| Hit testing through transforms | `layout::hit_test` | A dragged, offset element is still grabbed where it is drawn. |
| `DragSource` / `DropTarget` | `rndr_ui::drag` | Drag-and-drop of payloads between targets. Different job: it moves data, not a body. |

## Model

Physics owns an entity's **offset from its layout position** (`Prop::X`,
`Prop::Y`) and, optionally, its height. Layout stays authoritative for where
the entity *rests*; physics decides how far from that it is right now. This
keeps the ownership rule: layout owns placement, motion owns presentation, and
input to the physics layer is pointer samples plus app commands.

Three pieces, in phase order:

1. **Projection.** Given a position and a release velocity, where would it
   coast to under a deceleration rate? `project(x, v, rate) = x + v/k` with
   `k = −ln(rate)·1000`: the continuous decay scroll flings follow, at UIKit's
   rates. Pure
   function, public, unit-testable.
2. **Snapping.** Given the projected point and a set of snap points (or
   per-axis detents), pick the nearest, then spring there *starting with the
   release velocity*, so the motion is continuous with the throw.
3. **Bounds.** A rectangle (or per-axis range) the offset may not leave. While
   dragging, motion past an edge is rubber-banded with the same curve scroll
   uses; on release, an out-of-bounds target is clamped before snapping.

## Phases

### P1 — `Draggable`: drag, throw, snap

A core component that turns an entity into something you can pick up and
throw:

```rust
Draggable::new()
    .axis(Axis::Y)                       // X, Y or both
    .bounds([0.0, 0.0], [0.0, 420.0])    // offset range per axis
    .snaps([[0.0, 0.0], [0.0, 420.0]])   // rest points; nearest projected wins
    .lift(16.0)                           // Elevation while held
    .spring(Spring::new(0.45, 0.1))
    .deceleration(ScrollPhysics::NORMAL)
```

- **Input:** a primary press on the entity (or a named handle child) starts a
  drag; the offset follows the pointer 1:1 inside bounds and rubber-bands
  outside; `VelocityTracker` records samples; release projects, snaps and
  springs with the release velocity.
- **Events:** `DragStarted`, `DragReleased { velocity, target }`,
  `DragSettled { snap: Option<usize> }`. Apps read the snap index (sheet open
  or closed) rather than inferring it from pixels.
- **Commands:** `physics::snap_to(world, entity, index)` animates to a snap
  point programmatically (a button that opens the sheet), using the same
  spring, so pointer and keyboard paths land identically.
- **Keyboard and assistive tech:** a focusable draggable moves to the previous
  or next snap point with arrow keys and exposes its snap position as a value;
  no gesture-only state.
- **Reduced motion:** release goes straight to the chosen snap point; the
  height change still eases (shadow only), as elsewhere.
- **Cost:** no new render work; it writes the same lanes `motion::animate`
  writes.
- **Shared code:** projection and rubber-band move out of `motion::scroll`
  into the physics module; scroll keeps its behaviour and its tests.

Demo: a bottom sheet with closed / half / open detents, a drawer, and a deck
of cards you can toss left or right, each lifting while held.

### P2 — `Body`: free inertia inside bounds

An entity that keeps moving after release instead of snapping: exponential
decay at a deceleration rate (scroll's `Decay` run, generalised), and at a
bound either a spring back (rubber) or a reflection with restitution (bounce).
`physics::impulse(world, entity, velocity)` kicks it from code. This is the
"tossed object coasts and bounces off the walls" case, and the base for P3.

### P3 — Contacts between bodies (later)

Rounded-rect bodies that push each other: overlap resolution plus a velocity
impulse along the contact normal, stepped at a fixed timestep for
determinism. Only once P1/P2 have real use, and with a budget (tens of bodies,
not thousands). Out of scope until then: rotation dynamics, joints, gravity
wells.

## Behaviour and accessibility

- **Determinism:** analytic curves (springs, exponential decay) evaluated from
  the motion clock, not integrated per frame, so `ManualClock` captures and
  tests are exact. P3's fixed-step solver is the one exception and gets its
  own trace tests.
- **Interruption:** a press during a throw catches the entity where it is
  drawn (as scroll does), keeping the drag continuous.
- **Layout changes mid-motion:** the offset is relative to the layout
  position, so a resize moves the rest frame; snap points are offsets in that
  frame.
- **Hit testing:** already follows transforms; no change needed.
- **Reduced motion:** snaps without travel; no coasting in P2.

## Evidence

- **P1:** unit tests for projection and snap choice; Sim tests that a slow
  release returns to the nearest point, a fast flick carries to the far one,
  bounds rubber-band while dragging and clamp on release, a press mid-throw
  catches, keyboard moves between snaps, and reduced motion lands at once.
  Scroll fling tests stay green after the shared code moves. A capture strip
  of the sheet demo mid-throw.
- **P2:** decay distance matches projection; restitution bounce tests.
- **Performance:** the drag and coast paths add no allocations per frame; a
  probe with 100 draggables idle and one moving.

## Open questions

1. **Where it lives.** Proposal: `rndr_core::physics` (core component and
   systems, like `motion`), with sheet and drawer *components* in `rndr_ui`
   built on it later. Alternatively everything in `rndr_ui`.
2. **Handles.** Drag from the whole entity by default, or require an explicit
   handle (a sheet's grabber) so content inside stays scrollable and
   clickable? Proposal: whole entity by default, `Draggable::handle(entity)`
   to restrict it, and a drag starts only after a small slop (4 pt) so clicks
   on children still work.
3. **Nested scroll.** A sheet whose content scrolls needs the drag to take
   over when the content is at its top edge. Worth solving in P1, or leave it
   to the sheet component later?
