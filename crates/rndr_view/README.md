# rndr_view

Project a typed view tree onto [`rndr_ui`](../rndr_ui) widgets.

The crate is in the workspace and is not in the 0.9.0 crates.io upload order
(`publish = false`), the same as `rndr_graph`. Adding it to a release means
putting it in `scripts/check-package-archives.py` after `rndr_ui`.

This crate is the rndr side of a Grapheme view. It does not depend on any
`grapheme-*` crate. grapheme-ui depends on `rndr_view`, passes the catalog
document to the compiler, and implements [`ViewNode`] for its evaluated tree.

Bad props produce a [`Diagnostic`] and a usable fallback when the value can be
read. They do not panic. A widget that cannot be mounted returns [`ViewError`].

Install [`rndr_ui::UiPlugin`] before the first [`ViewBindings::sync`]. Values
on `Switch`, `Checkbox`, and `Slider` are host-owned: the widget shows the
prop you pass and emits a change event asking for the next value.

```text
cargo test -p rndr_view
cargo run -p rndr_view --example rndr_view_gallery
```

The example mounts a glass `Card` (`surface: "glass"`, `elevation: 12.0`)
containing a `Switch` and a `Slider`.

## Catalog

[`catalog/v0.json`](catalog/v0.json) is the document named `rndr-view/v0`.
[`catalog_json`] returns that text. [`ElementCatalog::parse`] accepts the same
shape as `GraphemeEngine::builder().element_catalog`:

```json
{
  "$catalog": "rndr-view/v0",
  "elements": [
    {
      "name": "Switch",
      "role": "switch",
      "content": false,
      "children": false,
      "props": [
        { "name": "label", "type": "String" },
        { "name": "value", "type": "Bool" },
        { "name": "enabled", "type": "Bool" }
      ],
      "events": [
        { "name": "change", "payload": [{ "name": "value", "type": "Bool" }] }
      ]
    }
  ]
}
```

Prop types are `Text`, `String`, `Int`, `Float`, and `Bool`. Payload param
types are `String`, `Int`, `Float`, and `Bool`. `Text` accepts any scalar.
[`adapters`] returns one [`ElementAdapter`] per element, and
[`AdapterSet::catalog`] is the merged catalog for that set.

| Element | Props | Events | Children |
| --- | --- | --- | --- |
| `Card` | `title: String`, `surface: String`, `elevation: Float` | | yes |
| `Surface` | `surface: String`, `elevation: Float` | | yes |
| `Callout` | `title: String`, `tone: String` | | yes |
| `Badge` | `label: Text`, `tone: String` | | |
| `Switch` | `label: String`, `value: Bool`, `enabled: Bool` | `change { value: Bool }` | |
| `Checkbox` | `label: String`, `value: Bool`, `enabled: Bool` | `change { value: Bool }` | |
| `Slider` | `label: String`, `value: Float`, `min: Float`, `max: Float`, `step: Float`, `enabled: Bool` | `change { value: Float }` | |
| `ProgressBar` | `label: String`, `value: Float`, `busy: Bool` | | |
| `ProgressRing` | `label: String`, `value: Float`, `busy: Bool`, `size: Float` | | |
| `Spinner` | `label: String`, `size: Float` | | |
| `Avatar` | `name: String`, `size: Float`, `status: String` | | |
| `Button` | `label: String`, `variant: String`, `enabled: Bool` | `click {}` | |
| `Text` | `content: Text`, `role: String` | | |
| `Glow` | `color: String`, `radius: Float`, `intensity: Float` | | yes |

`surface` is a material prop. `glass` maps to
`SurfaceAppearance::glass(Material::glass(), Token::Glass)`. `material` and
`panel` use the same optical material with `Token::Material` and
`Token::Panel`. `canvas`, `navigation`, `content`, `raised`, `overlay`, and
`transparent` are solid planes. `solid` keeps the widget's own recipe.
`elevation` writes `light::Elevation` on the root. `Card(surface: "glass",
elevation: 12.0)` is both.

`Button` `variant` is `primary`, `secondary`, `quiet`, or `destructive`.
`Text` `role` is a [`Typography`](../rndr_ui) role (`reading`, `title`,
`heading`, `label`, `emphasis`, `secondary`, `caption`, `overline`, `code`).
`Callout` `tone` is `info`, `success`, `warning`, or `danger`. `Badge` adds
`neutral` and `accent`. `Avatar` `status` is `online`, `away`, `busy`,
`offline`, or `none`.

`Glow` is the v0 effect wrapper. It inserts `fx::Glow` on a column and
removes that component from [`ElementAdapter::on_evict`]. `Shimmer` and
`Motion` are later wrapper elements.

An unknown prop is reported and ignored. An `Int` used where a `Float` is
declared is reported and used. A required blank label is a [`ViewError`].

## Adapter contract

```rust
pub struct ElementAdapter {
    pub catalog: CatalogElement,
    pub project: ProjectFn, // (ctx, parent, node) -> Result<Projected, ViewError>
    pub update: UpdateFn,   // (ctx, entity, node) -> Result<(), ViewError>
    pub events: Vec<EventRoute>,
    pub on_evict: EvictFn,  // (ctx, entity)
}
```

`project` creates the widget. `update` runs when the same key still has the
same element kind and mutates that entity. [`Projected`] is the root and the
content slot. Leaves use the root as the slot. [`ViewBindings::sync`] walks
the tree, orders children, and calls `on_evict` before despawning a key that
disappeared or changed kind.

[`ViewNode`] is the hot-path input. It exposes `kind`, `key`, scalar
[`PropSlot`] values, and children. It does not take `serde_json::Value`.
[`NodeTree`] is the owned form used by tests and the gallery.

[`EventRoute`] reads one rndr event type and emits a catalog event plus
payload:

| rndr event | Catalog event | Payload |
| --- | --- | --- |
| `SwitchChanged` | `Switch.change` | `value: Bool` |
| `SelectionChange::Checked` | `Checkbox.change` | `value: Bool` |
| `SliderChange` | `Slider.change` | `value: Float` |
| `ActionIntent` | `Button.click` | empty |

[`drain_events`] reads the current frame, including button intents still
sitting in the action queue. After [`rndr_core::take_action_intents`], call
[`route_action_intent`] for each intent. Tell buttons apart by
[`RoutedEvent::entity`]. [`ViewBindings::set_command`] stores the
`HostIntent::Command` token for a button key; the host reads that token back
with `rndr_ui::controls::host_intent`.

## What grapheme-ui does next

This crate stops at the rndr widgets. grapheme-ui still has to:

1. Depend on `rndr_view` (the `desktop` feature already depends on `rndr`;
   `rndr_view` must not depend back).
2. Pass [`catalog_json`], or a catalog document that includes these elements,
   to `GraphemeEngine::builder().element_catalog`. Merge it with
   `grapheme-ui/v1` (`Column`, `Row`, `Stack`, `Spacer`, `TextField`, and the
   layout props grapheme-ui already owns). `Text` and `Button` in v0 add
   `role` and `variant`; decide which catalog entry wins before compiling.
3. Implement [`ViewNode`] for the evaluated node. A borrowed wrapper over
   `EvalTree` / `EvalNode` can map `prim` to `kind`, the runtime key to
   `key`, `PropValue::{Bool, Int, Float, String}` to [`PropSlot`], and child
   ids to `with_child`, without building a `serde_json::Value` per node.
4. Replace the hand-written project table for these widgets with
   [`ViewBindings::sync`] under the surface root. Keep grapheme-ui's own
   projectors for `Column`, `Row`, `Stack`, `Spacer`, and `TextField` until
   those move onto adapters. Call `set_command(key, token)` from the existing
   action-id map before sync.
5. Drain [`drain_events`] / [`route_action_intent`] on Update, map
   `entity` back to the node key and the bound action id, and invoke with the
   payload. The widget does not write the store. The next snapshot's `value`
   prop is the acknowledgement.

`SurfaceBuilder::register` and moving grapheme-ui's built-ins onto this
registry are that follow-up, not this crate.
