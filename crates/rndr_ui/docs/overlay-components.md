# Desktop overlay components

Install `rndr_ui::UiPlugin` once. These components use the existing theme, generic
interaction dispatcher, virtual collection rows and anchored-popup layout. They
are GPU-free and usable in a headless `App`/`Sim`. Runtime timers wake an idle app;
there is no continuously running animation just to check a deadline.

As with the existing desktop APIs, call
`rndr_ui::apply_theme_bridge(world, UiTheme::default())` (or your chosen theme)
when mixing semantic UI with raw core labels/editors. `UiPlugin` deliberately
leaves the host's core theme alone. The example installs this opt-in bridge.

Run all three together:

```sh
cargo run -p rndr --features ui --example overlay_components
# Offscreen evidence, including the open choices and hover preview:
cargo run -p rndr --features ui --example overlay_components -- --capture target/overlays-light.png
cargo run -p rndr --features ui --example overlay_components -- --dark --capture target/overlays-dark.png
```

## Editable combobox

```rust
use rndr_ui::{ComboBox, ComboOption, UiId};
use rndr_ui::palette::PaletteProps;
use rndr_ui::collections::ItemId;

let mut props = PaletteProps::new("Environment"); // accessible name
props.placeholder = "Choose an environment".into();
props.width = 320.0;
props.list_height = 160.0;
let mut production = ComboOption::new(3, "Production");
production.enabled = false;
let combo = ComboBox::mount(world, parent, UiId(12), props, &[
    ComboOption::new(1, "Development"),
    ComboOption::new(2, "Staging"),
    production,
])?;
combo.set_selected(world, Some(ItemId(1)))?; // silent programmatic selection
assert_eq!(combo.selected(world), Some(ItemId(1)));
```

A choice has a stable `ItemId` with the high bit clear, a nonempty title and an
`enabled` flag. IDs must be unique. A repeated mount under the same parent/key
updates choices/metrics in place. Invalid catalogs/properties are rejected before
mutation. Removing/disabling the committed choice clears the committed ID without
silently choosing another one; current draft text is retained. `PaletteProps`
supplies the existing name, placeholder, metrics and empty-result presentation;
command modes, groups and async catalog policy are not part of this API.

The field is inline and is the sole Tab stop of the combobox. Its detached listbox
opens on focus, a field click, editing or Up/Down, without moving focus. Filtering
uses the command palette's Unicode-normalized fuzzy subsequence matcher and row
renderer, including matching disabled choices (which remain discoverable).

- Arrows, Home/End and Page Up/Down change **highlight**, not the committed ID.
- Enter or an accepted row click commits an enabled choice and closes the list.
  Hovering a row never commits. Re-selecting a committed row still works.
- `ComboBoxChanged { root, id }` is a user commit event. As with other UI events,
  events emitted by an Update controller are visible on the next app update.
- `text()` reads the current draft. `selected()` reads the committed ID. A draft
  need not equal a committed option; arbitrary text is never implicitly committed.
- Escape restores the committed label (or empty text if no selection) and closes
  only the list. A second Escape is left to the host.
- Tab/Shift+Tab closes without committing, retains the draft and uses the canonical
  application Tab order. It does not trap focus or dismiss another popup scope.
- Composition/preedit/aggregate IME commits are left to the field interpreter.
  Composition Enter/Escape/arrows do not navigate, commit or restore the draft;
  composition Tab stays with the field. Synthetic/released/repeated Enter cannot
  commit. Modified navigation is left to the text interpreter.
- Blur, outside focus movement and loss of availability dismiss the list.

`open()`/`close()` never request focus. `destroy()` removes both owned trees. The
popup retires if its inline owner is removed. It is passive/nonmodal and does not
replace an existing `Popover`, `Dialog` or command-palette focus scope. Standalone
command palettes retain their original selection-follows-navigation behavior.

Accessibility projects an editable `ComboBox`, expanded state, controlled
`ListBox` and realized active descendant. Option selected state follows the
committed choice, not the highlight. Disabled options remain disabled in the
accessibility tree. Closed lists have no active-descendant/control references.

## Hover card

```rust
use rndr_ui::{HoverCard, Typography, text};
let card = HoverCard::new(world, anchor, "Workspace details")?;
text(world, card.root, "Workspace", Typography::Heading)?;
text(world, card.root, "Rich, ordinary RNDR content.", Typography::Label)?;
```

The anchor must be a live layout entity and keyboard-focusable. The card is a
300-point preferred-width anchored, themed surface (at least as wide as its anchor,
and clamped to the viewport). Populate its root with **informational**
content, not actions that need a focus transfer. Use a `Popover` for interactive
content or essential actions. Make the anchor's accessible name indicate that a
preview is available; do not make hover-only content the sole way to access
important information.

Hover opens after 250ms; anchor keyboard focus opens immediately. A 180ms close
grace lets the pointer cross the anchor/card gap. Hit testing respects clipping,
covering surfaces and modal floors. Moving into the card keeps it open. Escape
also cancels a pending opening, and suppresses reopening until pointer and focus
leave. An outside press, window blur or unavailable anchor dismisses it. It never
requests focus. The usual popup layout flips/clamps the card into the viewport
and scrolls overly tall content. A visible card adds a `DescribedBy` relation to
its anchor, preserving any existing descriptions. Closing/removing it removes
only its own relation.

`dismiss()` retains content and suppresses immediate reopening. `destroy()`
removes content/timer ownership. Removing the anchor retires the detached tree,
including when an unrelated popup scope is open.

## Stacked toasts

```rust
use rndr_ui::ToastStack;
use std::time::Duration;
let notifications = ToastStack::new(world, page, 3)?;
let saved = notifications.push(world, "Saved your changes", Some(Duration::from_secs(5)))?;
let persistent = notifications.push(world, "Sync needs attention", None)?;
// Later, explicit programmatic dismissal:
persistent.dismiss(world)?;
```

A stack accepts 1–8 notifications and is anchored to an application-owned layout
root, in the viewport's bottom trailing corner. A full stack returns
`UiError::InvalidProps` **without evicting a notification or its focused close
button**. Hosts can coalesce repeated notifications before pushing. Empty
messages and zero timeouts are rejected. A stale handle returns `UiError::Stale`.

Each toast has a fixed 76-point row, a full accessible message and an explicit
release-activated close button. Visual text is single-line/ellipsized; long
content belongs in a richer persistent application surface. The bounded stack
scrolls when the viewport cannot hold all rows. Toast order is insertion order
(top to bottom), not an unbounded queue.

Publication/expiry never steals focus or creates a modal/focus trap. Expiry pauses
while the pointer or keyboard focus is inside the toast; after leaving, an overdue
toast expires at the next 500ms retry. `None` has no timer. Explicit dismissal of
a focused toast restores the last eligible focus outside this stack, falling
back to its anchor when eligible. Explicit dismissal otherwise leaves focus
alone. Removing the anchor or calling `destroy()` retires the tree and timers.

Toasts are `AccessRole::Status` with `LiveRegion(LivePoliteness::Polite)`. The
existing renderer bridge maps that to AccessKit's polite live setting, while
preserving the full message even when its visible label is ellipsized. These are
**in-application notifications**, not OS notification-center integrations. Exact
announcement timing, live insertion support, coalescing and speech depend on the
native accessibility adapter and screen reader. No guaranteed speech queue or
native notification delivery is promised. Do not use a timed toast as the only
record of important information; use persistent notifications for messages that
must remain available.

## Evidence and boundaries

`crates/rndr_ui/tests/overlay_components.rs` covers state, actual key/pointer
routes, disabled choices, distinct highlight/selection, IME guards, Tab/Escape,
retained updates, timer debouncing/expiry, crossing/occlusion, overlay lifetime,
focus preservation, narrow viewports, and supported accessibility components/tree
projection. Existing palette, collection, popup, focus and renderer tests guard
shared behavior. Offscreen captures establish appearance/layout, not physical
keyboard, native IME, VoiceOver/NVDA/Orca or multi-monitor certification.

## Appearance

The combobox field is a translucent ink-tinted surface with a hairline that
takes the accent while focused (the keyboard focus ring when focus is
visible), and a chevron that turns while the list is open. The list hugs its
rows up to `list_height`; the highlighted row takes a soft accent tint and
the committed choice a trailing check, with no ring, since focus stays in the
field. Standalone command palettes keep their own appearance.

Hover cards and toasts are floating cards with continuous corners and a
two-layer shadow, and they fade and rise into place (still under reduced
motion). A toast stack is a clear column of separate cards, each wrapping its
message and sizing to it, with a round dismiss button that tints on hover;
the stack is placed from the toasts' measured heights.
