# rndr_ui — semantic components and data editors

An additive, opt-in, GPU-free library above `rndr_core`. The integration/hygiene baseline `0b997b4` includes semantic foundations, operating controls, ListView/TreeView, DataTable, PropertyInspector, Checkbox, SingleSelect and MultiSelect. The owner integrated the data editors and selection controls after review/corrections and hands-on gallery testing. That is not cross-platform native certification. [Current status and boundaries](https://github.com/EntasisLabs/rndr/blob/main/docs/ui-status.md) supersede stale candidate/gate prose in historical A0/A1/A2 records; archived evidence and canonical proposals remain unchanged.

Use this crate directly for headless composition, or enable the facade's `ui` feature and import `rndr::ui`. No semantic names are glob-exported into `rndr`'s legacy root. 0.6.0 publishes this crate. `ui` stays off by default on the facade. The version is a 0.y release, not a 1.0 stability promise, and the checks below are not cross-platform native certification.

## Data browsers (first milestone)

Composable, application-owned `collections::ListView` and `collections::TreeView`
now provide stable-ID rows, passive composition slots, independent focus/selection/
activation, themed scrolling and hierarchical navigation. The standalone interactive
`data_gallery` demonstrates mutation, filtering, resizing and application paging over
10,000 records. It does not own filesystem or database data.

See [API, exact dependency prep/launch commands, limits and roadmap](https://github.com/EntasisLabs/rndr/blob/main/docs/data-components.md).
Selection modes are `None` and `Single`, plus `Multiple` and `Range` on lists and tables. This crate is 0.y: an exhaustive match on `SelectionMode` outside the workspace needs an arm for the new variants. Hosts that set `None` or `Single` still see `Selected(Option<ItemId>)`. `Multiple` and `Range` emit `SelectionSetChanged` with no id list; the host reads the set from the handle. Retained rows are budgeted, **not virtualized**. `ListView::mount_virtual` adds viewport-bounded uniform rows, and `ListView::mount_variable` adds supplied variable heights on the same handle, with stable logical keys, explicitly ephemeral composed subtrees, exclusive nested-control input ownership, and shared core scroll geometry. The command palette uses the uniform mount, or the variable mount when its rows have subtitles. `diff::DiffView` presents host-supplied hunks on that variable mount and keeps `SelectionMode::None`. See [virtual lists](https://github.com/EntasisLabs/rndr/blob/main/docs/virtual-list.md), [diff presentation](https://github.com/EntasisLabs/rndr/blob/main/docs/diff-presentation.md), [selection modes](https://github.com/EntasisLabs/rndr/blob/main/docs/selection-modes.md), and [headless evidence](https://github.com/EntasisLabs/rndr/blob/main/evidence/unified-list/report.md).
[DataTable/PropertyInspector](https://github.com/EntasisLabs/rndr/blob/main/docs/data-editors.md) compose application-owned data and draft → validate → explicit commit. [Selection controls](https://github.com/EntasisLabs/rndr/blob/main/docs/selection-controls.md) are reusable independently and inside the inspector; selecting a draft does not silently write the application model.

On collection rows, screen-reader **Activate selects**, like clicking; keyboard **Enter emits `Activated(id)` without selecting**. These are deliberately separate contracts, not interchangeable action names.

## Install and compose

```rust
use rndr_core::*;
use rndr_ui::*;
let mut app = App::new();
app.add_plugin(UiPlugin); // interaction + scrolling + styling; idempotent, no Shell
let parent = app.world_mut().spawn((Layout { width: Size::Fill, ..Layout::column() },));
let card = Card::mount(app.world_mut(), parent, UiId(1), "Reading").unwrap();
let paragraph = text(app.world_mut(), card.content, "Quiet document content", Typography::Reading).unwrap();
card.adopt(app.world_mut(), paragraph).unwrap(); // explicit transfer of lifetime ownership
app.update();
```

`UiTheme` is explicit Light/Dark plus Standard/High contrast, independent UI/reading text scales and Comfortable/Compact density. Density does not reduce type size. Colors are semantic sRGB roles; only documented tested foreground/background pairs have a contrast guarantee. Strong/subtle strokes are distinct. Focus width **and gap** are independent tokens, not selection/accent; A2 operating controls now render a distinct reserved focus ring/gap and independent selected marker; native focus/capture behavior remains unverified. `Glass`, `Material`, and `Panel` are translucent in standard contrast and opaque in high contrast. They are fills over a window backdrop, not a claim that the compositor's vibrancy or Mica was captured.

`UiTheme::palette` is a `ColorPalette`: the standard-contrast color for every token in light and dark. The default is RNDR's palette. An application starts from `ColorPalette::default()` and replaces the tokens it owns with `set` or `with`, so the palette is always complete; built-in controls, the core theme and the markdown theme all read it. High contrast ignores it and keeps its own opaque palette. Nothing checks a custom palette's contrast, so keep the documented pairs readable. Text has five tiers, `Text`, `Secondary`, `Tertiary`, `Quiet` and `Faint`. In RNDR's palette each tier is lighter than the one above it on `Canvas`, `Navigation`, `Content` and `Raised`, `Tertiary` is at least 4.5:1 and `Faint` at least 3:1. `Link` is hyperlink text and defaults to the `Accent` color.

`reading_layout` / `reading_layout_at_measure` return ordinary core Layout values, with a nominal adjustable 55–75 character reading measure and narrow-width padding. Hosts supply available width on resize. These are passive recipes, not a second layout engine or window lifecycle. All text heights hug real wrapped content. Separator is decorative, not the sole boundary for a future interactive control.

`rndr_ui::identity(world, entity)` reads a mounted component root's parent-scoped
UiId without a registry or renderer dependency. Pass it as the read-only identity
adapter to [component-targeted headless capture](https://github.com/EntasisLabs/rndr/blob/main/docs/component-capture.md)
for real offscreen pixels and same-frame subtree geometry. Internal/borrowed
nodes and virtual row logical ItemIds are not component UiIds.

## Markdown and core theme integration

[Host-filled markdown blocks and the theme bridge](https://github.com/EntasisLabs/rndr/blob/main/docs/markdown-host-slots.md) keep parsing/streaming in core while trusted hosts mount real controls/live values. `UiTheme::core_theme()` / `markdown_theme()` are pure mappings; `apply_theme_bridge(world, theme)` explicitly replaces this world's UI/core/markdown/default-reading-style resources. Reapply on each theme change; installing UiPlugin alone still leaves core themes untouched. The bridge updates retained markdown/editor/default core consumers without a reverse dependency or global watcher. Explicit per-entity styling remains an override. Markdown slots own attached descendants and cascade on removal, unlike Card's borrowed/adopted-content contract. See the `markdown_gallery` example for streaming, real focus/activation and theme toggling.

## Ownership and precedence

- Existing authored core `Color` (including alpha-zero), `Label.color`, `TextStyle`, `Radius`, and nonzero padding/gap win. Unstyled entities and the core `Theme` resource are untouched.
- App `UiStyle` properties override component `UiRecipe` defaults. Use `UiColor::Explicit` for a persistent explicit override; explicit transparent is never treated as an absent token. App overrides survive Card/Callout recipe updates.
- Only still-owned primitive properties are rethemed. An observed direct primitive mutation/removal relinquishes that property until the semantic property is detached/readded. A direct write equal to the last owned value is intrinsically indistinguishable; use an Explicit UiStyle override or detach first when transferring same-value ownership.
- `detach_style` immediately removes both semantic layers and restores only still-owned primitive state. Removing layers manually releases on the next Layout. It never rolls back app takeovers, removes caller content, or rewrites a buffer/history.
- Stable `UiId` is unique under a parent. Repeated same-family mount updates in place; root/content IDs, caller state, focus and scroll survive. Family collisions and stale handles are errors, not replacement/despawn. Theme changes do not rebuild components.
- Direct content-slot attachments are **borrowed**. `adopt` explicitly transfers a plain subtree; adoption rejects cycles/existing owned UI components. Destroy deletes only owned nodes and detaches borrowed subtrees alive. It clears only owned focus/capture/intents through core teardown APIs. Hosts retain borrowed handles and are responsible for reparenting them after detachment.
- Installation lasts for the App lifetime. Plugin uninstall is intentionally unsupported; repeated installation is a no-op, not a duplicate set of bindings/systems or a reset of queues.

## Desktop foundation

The first post-observation pass uses Inter UI/reading requests, a restrained neutral palette, separate neutral hover/pressed surfaces, rounded controls, transparent inactive focus layers, and compact supporting hierarchy. `Typography::Emphasis` is the small semibold supporting role; `UiStyle::editor()` supplies semantic ink/surface/code typography without replacing core input/history. A direct toolbar control can opt into `controls::ToolbarContentWidth` for measured action widths in rows and full-width stacked fallback. That marker owns `Layout.width` while attached; unmarked controls keep their authored sizing contract. The next layout after marker removal, leaving a toolbar or toolbar teardown restores the saved authored width, without undoing a subsequent caller takeover. Caller width changes made while attached are saved for eventual release.

Native startup now upgrades only core's untouched implicit bitmap engine, even after an early `App::update`. Explicit/custom engines, customized fallback configuration and TextFace are preserved. Cached label UVs/metrics are invalidated on engine replacement. This is not a promise of smooth typography in a no-Parley build. See [historical pass details](https://github.com/EntasisLabs/rndr/blob/main/docs/design/visual-polish-pass-1.md). The later owner gallery checks and integrations are summarized in [current status](https://github.com/EntasisLabs/rndr/blob/main/docs/ui-status.md); historical tool image-delivery failures are not a claim that the saved PNGs were invalid.

## Fonts and honest limits

Families are requests to the already installed text engine. UiTheme now requests the already-bundled Inter for UI/reading and `monospace` for code. Build the native gallery with `parley` (plus `observe` when inspecting); `--no-default-features --features accesskit` alone still deliberately selects the bitmap path. The GPU-free default fallback is the existing public-domain 8×8 ASCII bitmap (font8x8 / IBM VGA provenance in `rndr_paint::font`), not a newly bundled system font or a native typography certificate. The existing renderer/text-engine adapters can supply richer faces. No new fonts/assets or platform font resolver were introduced. Headless IME cases for CJK and Arabic preedit, commit, cancel, and caret keys are in [the complex-script note](https://github.com/EntasisLabs/rndr/blob/main/docs/ime-complex-scripts.md). `reading_layout` is still half an em times the character count, which is a poor column estimate for CJK and Arabic. OS input methods, glyph outlines, and physical DPI remain an open manual matrix. Code font family requests do not guarantee a different face in the bitmap fallback.

AT `SetValue` is explicitly rejected via `UnsupportedSetValue`; no raw Label/Buffer mutation substitutes for a validated editor/history operation. This is a deliberate supported safety outcome. Other A1 APIs, cardinality limits and manual tab/panel prerequisites are documented separately in the decision record.

## Where to start

Read [the status note](https://github.com/EntasisLabs/rndr/blob/main/docs/ui-status.md) first. Then, depending on the
surface:

- Collections and the virtual window: [data components](https://github.com/EntasisLabs/rndr/blob/main/docs/data-components.md) and [virtual lists](https://github.com/EntasisLabs/rndr/blob/main/docs/virtual-list.md). The `data_gallery` and `virtual_list_gallery` examples exercise them.
- Editors and selection: [data editors](https://github.com/EntasisLabs/rndr/blob/main/docs/data-editors.md) and [selection controls](https://github.com/EntasisLabs/rndr/blob/main/docs/selection-controls.md).
- Slider, range, number stepper, tooltip, and toast: [basic inputs](https://github.com/EntasisLabs/rndr/blob/main/docs/basic-inputs.md). The `inputs_gallery` example applies their requests. Date and color pickers are not in this crate yet.
- Command palette: [command palette](https://github.com/EntasisLabs/rndr/blob/main/docs/command-palette.md). `CommandPalette` is the widget. `cargo run -p palette` is a caller.
- A focusable split: [split sash](https://github.com/EntasisLabs/rndr/blob/main/docs/split-sash.md). `split::SplitSash` keeps core `Splitter` drag and clamping, and adds a slider role, arrow keys, Home/End, double-click reset, and a ratio event. The `split_gallery` example nests one.
- Editor and document tabs: [tab strip](https://github.com/EntasisLabs/rndr/blob/main/docs/tab-strip.md). `tabs::TabStrip` scrolls, closes, reorders, and asks the host to split. The `tab_strip` example drags a tab across a `SplitSash`.
- A virtualized tree: [virtual tree](https://github.com/EntasisLabs/rndr/blob/main/docs/virtual-tree.md). `tree::VirtualTree` keeps the host's nodes and realizes only the visible rows. The `tree` example expands, selects, drags, and times a large model. `cargo run -p rndr_ui --example tree`.
- A host-filled markdown block: [markdown slots](https://github.com/EntasisLabs/rndr/blob/main/docs/markdown-host-slots.md) and the `markdown_gallery` example.
- Pixels of one component: [component capture](https://github.com/EntasisLabs/rndr/blob/main/docs/component-capture.md). `capture_isolated` paints the target subtree on its own.

Headless checks:

```sh
cargo test --offline --locked -p rndr_ui
```

A seeded input soak of these components, plus Liquid blocks, is
`rndr_liquid_ui`'s `fuzz_gallery` test. It runs under `cargo test --workspace`.
The longer soak is ignored; see that test for `RNDR_FUZZ_SEED` and
`RNDR_FUZZ_FRAMES`.

Write any new paint dumps under `local-captures/` (gitignored) or another
directory outside the repo. Do not add them under `evidence/`.

## Historical galleries

`operating_gallery` and `passive_gallery` are the older A2 and passive
fixtures. They still run, and the passive golden tests still compare real
paint display lists. They are not the map of the crate. Their write-ups are
`docs/design/A2-components.md` and `docs/design/A0-A1-checkpoint.md`.

Native OS assistive technology, preferences, input methods, and physical DPI
were not certified by those galleries. The live `observe` probe records what a
Unix window submitted. Headless component capture is the separate
[capture](https://github.com/EntasisLabs/rndr/blob/main/docs/component-capture.md) path. Complex-script limits are in
[the IME note](https://github.com/EntasisLabs/rndr/blob/main/docs/ime-complex-scripts.md).

## Desktop surfaces and widgets

Use `SurfaceAppearance` on a regular layout node, or call `set_appearance`
through `Surface`, `Card`, `Toolbar`, `Popover`, or `Dialog` handles. A glass
face uses the same `Material::glass()` as low-level layout and paints behind
ordinary child widgets. The fallback color is resolved against the current
`UiTheme`; high contrast and the app-owned `Transparency::Reduced` preference
select the opaque fallback. Use the appearance API rather than writing a raw
`Color` or `Material` on that same node. Explicit primitive overrides are
preserved and are not governed by the transparency policy.

For a label or icon sitting directly on glass, opt into
`UiStyle::foreground_backing()` on that foreground node. The local opaque
backing pairs content and ink colors without washing out the entire glass face.
`SearchField` includes this treatment by default. It exposes its canonical
`TextField` entity for `TextChanged` and `Submitted`; filtering, suggestions, and
search results remain app policy. The clear action reserves its space, so the
field does not resize as the query changes. `SwitchChanged` reports user-driven
changes; programmatic setters are silent. The switch value updates immediately
while its thumb eases in place. Set `InteractionMotion::snap()` to turn off
control-feedback animations; they also respect the system Reduce Motion setting.

A selected `NavigationRow` is marked by its fill alone, with no edge bar.
(`QuietSelection` is deprecated: its behaviour is now the default.)

Mount your own controls into a `SettingsRow`'s `content` slot and group rows in
`SettingsSection`. A width-filling control such as a `Slider` in a trailing row
slot should receive a width from the caller. `Popover` and `Dialog` take normal
widget trees. Populate `OverlayHandle::root`, then open with an optional initial
focus target. Both trap Tab, dismiss on Escape, and return focus to their anchor
when eligible. An outside press closes a popover but does not close a dialog.
Use `close` to retain state and `destroy` to remove the overlay subtree.

`Sidebar` mounts a titled navigation panel: `SidebarSection`s of
`NavigationRow`s with optional leading icons, plus footer rows pinned to the
bottom. Selection is host-owned, as on `NavigationRow`: activating a row
requests its `HostIntent`, and the app calls `SidebarHandle::select`. On
glass, rows stay clear and selection is a lighter glass pill that glides
between rows, across sections and into the footer; with reduced transparency
or high contrast the panel and rows use their opaque fills, with the selected
row's fill marking selection. Re-mounting updates labels, icons, intents and
selection in place; adding, removing or reordering items rebuilds the rows. Run
`cargo run -p rndr --features ui --example sidebar`.

`ProgressBar` and `ProgressRing` show a fraction done (`Some(0.0..=1.0)`)
or a busy state (`None`); `Spinner` is a busy ring and `Skeleton` a
shimmering placeholder block. Progress widgets are announced as progress
indicators with their value, which assistive technology cannot set; skeletons
are decorative, so mark the loading region busy yourself. Values ease with
the interaction duration and jump with `InteractionMotion::snap()`; the busy
loops and shimmer hold still under reduced motion. Colours come from the
theme's ink and accent each frame, so the same widgets work on glass and
solid surfaces. Run `cargo run -p rndr --features ui --example feedback`.

`Badge` is a short capsule label in a `BadgeTone` (neutral, accent, info,
success, warning, danger), announced by its text. `Keybind` draws a shortcut
as one chip per key, such as `["⌘", "K"]`; its accessible name spells common
symbols out ("Command K"). Both tint the theme ink rather than painting an
opaque fill, so they sit on glass. Use `separator` between stacked content
and `vertical_separator` between side-by-side content. Run
`cargo run -p rndr --features ui --example display_pieces`.

`RadioGroup` shows a `SingleSelect`'s choices inline and shares its contract:
`SelectionProps`, `SelectOption` identities, and a `SelectionChange` request
(or `ChangeHandler`) that the host accepts by mounting again with the new
value. The group is one Tab stop; arrow keys move between enabled options,
wrapping, and request each one. `Accordion` stacks titled sections whose
bodies are slots for your content (`AccordionHandle::content`). Content stays
mounted while a section is closed, out of reach of focus and assistive tech
once collapsed. Header clicks toggle a section and report `AccordionToggled`;
`set_open` is silent. Pass `single` to keep at most one section open. Run
`cargo run -p rndr --features ui --example choices`.

`MonthPicker` is a compact month for choosing a day, with dots on marked ones.
`MonthView` is a full month that grows with its parent: long events run across
their days, and a crowded day says how many more it has. `HourGrid` shows one to
seven days hour by hour: overlapping events share the width, all-day ones sit
above, and a line marks the current time. All three are controlled. They take
their dates as `CalendarDate`s and report `CalendarPicked`; mount again to
accept it. Arrow keys move by day, Page Up and Page Down by month or by the
days shown. None paints a plane, so style the handle's `sheet` to give it one.
An `HourGrid` with `editable` set also reports `CalendarDragged` when a range is
dragged out, or an event is moved or pulled by its edge. Escape cancels a drag.

`Conversation` shows messages between people, oldest first: bubbles that fit
their text, runs that share one time, and a heading for each day. It stays at
the newest message until the reader scrolls up, then offers a button back. Put
your own content under a message's text with `ConversationHandle::extras`. Add
core's `SelectablePlugin` to let readers select the text.

`SegmentedControl` puts a few options in a glass capsule with a lighter pill
that glides to the selected one. It is a `RadioGroup` underneath: the same
`SelectionProps`, `SelectOption` and `SelectionChange` contract, one Tab stop
and wrapping arrow keys. The capsule sizes to its segments one frame after
they lay out. `Composer` is a message field and a round send button in a glass
capsule: Enter or the button sends the draft as `ComposerSubmitted` and clears
it, and a blank draft cannot be sent. Like any shadow, glass shadows are
clipped by their parent, so give these surfaces a little room. Run
`cargo run -p rndr --features ui --example workspace_mock` for the full
workspace screen built from these components.

Run `cargo run -p rndr --features ui --example desktop_widgets`. Scroll Field
Notes underneath the toolbar; use **F6** to toggle transparency and **F7** to
change light/dark without moving focus. The gear opens the modal preferences;
the info button opens an anchored popover. Pass `--photo path/to/image.jpg` for
a photographic backdrop, or use the bundled-in-code color study with no asset.
`--capture output.png` writes an offscreen 2× frame instead of opening a window.

`ComboBox` is an inline editable field backed by the command palette's filtered
virtual choices, with separate highlight and committed selection. `HoverCard`
adds a hover/focus-discoverable rich preview without taking focus. `ToastStack`
provides bounded nonmodal notifications with explicit dismiss, polite live status
semantics and optional timed expiry. Run
`cargo run -p rndr --features ui --example overlay_components`.
See [overlay component usage and platform limits](docs/overlay-components.md).
