# rndr_canvas

Headless canvas documents for whiteboards and design tools: ink, text,
shapes, lines, images, groups and frames, edited through transactions with
undo/redo, picked and arranged with scene geometry, and saved through a
`CanvasStore`.

This crate has no rendering or UI dependency. Painting and the interactive
editor are separate layers built on top of it.

## Documents

A `Document` has an id, revision, title, pin flag, timestamps, a `Scene` and
the bitmap `Asset`s it references. Scene nodes are listed back to front;
`parent_id` nests nodes under groups and frames. Coordinates are scene
units, and each node's `Transform` is relative to its parent, rotated in
degrees about the center of its box. Camera, selection and other editor
state never go into a document.

Scenes use the same JSON as Medousa Create version 3. `Scene::default()`
writes the `rndr-canvas` v1 header and `Scene::medousa()` the
`medousa-create` v3 one; both are read and validated the same way and keep
their header when saved. A frame's `design_source` is kept as opaque
`Node::origin` data.

### Pages

A scene may hold several pages, each a separate canvas:

```json
{
  "schema": "rndr-canvas", "version": 1, "background": "transparent",
  "pages": [{ "id": "p_one", "name": "Page 1" }, { "id": "p_two", "name": "Ideas" }],
  "nodes": [
    { "id": "a", "parent_id": null, "...": "on the first page" },
    { "id": "b", "page": "p_two", "parent_id": null, "...": "on Ideas" },
    { "id": "c", "parent_id": "b", "...": "on Ideas, with its parent" }
  ]
}
```

- `pages` lists the pages in order; it is left out when empty, and a scene
  without it is a board of one page, so every scene written before pages
  reads unchanged.
- A root node names its page with `page`; left out, it is on the first
  page. Only root nodes name a page, and it must be listed. Descendants
  are on their root's page.
- Page ids follow node id rules; names are 1 to 256 characters, not blank.
  A scene has at most 100 pages.
- The `set_pages` operation replaces the list: it adds, renames and
  reorders pages, and removes every node on a page it leaves out, in the
  same step. A scene with pages keeps at least one. When the first page
  moves, the roots that named no page are given its id, so they stay on it.
- `rndr_canvas::pages` has `nodes_on`, `on_page` and `page_of`.

## Editing

Every change is a `Transaction`: an id, the revision it was made against,
an undo label and a list of `Operation`s (`put_node`, `remove_node`,
`reorder`, `set_background`, `rename`, `pin`, `set_pages`). `CanvasRecord` is the single
place a document changes:

- A stale `expected_revision` fails with `CanvasError::Conflict(current)`.
- The batch applies to a copy and the result is validated before it is
  kept, so a failing batch changes nothing.
- Removing a node removes its descendants.
- A retried transaction id with the same input returns the original result
  with `duplicate: true`; the same id with different input is refused.
- Each transaction pushes an undo step (up to 100 steps or 4 MiB) and
  clears redo. `HistoryRequest` undoes or redoes one step as a new revision.

Validation limits match Medousa Create: 10,000 nodes, 250,000 ink points,
an 8 MiB scene, 256 assets of up to 25 MiB each, finite bounded numbers,
hex or `transparent` paint, acyclic hierarchies under groups and frames,
and text spans on UTF-16 boundaries.

## Storage

`CanvasStore` creates, gets, lists (cursor pages sorted by id), edits,
soft-deletes documents and imports bitmap assets (PNG, JPEG, GIF, WebP,
named `a_<sha256>`).

- `MemoryStore` keeps everything in memory.
- `FsStore` writes `documents/<id>.json` and `assets/<id>/<asset_id>` under
  a root directory. Writes go through a synced temporary file and a
  rename, and each request holds an exclusive OS file lock on the
  document, so processes sharing the directory serialize their edits.

## Geometry

`SceneIndex` wraps a node list for queries and edits:

- transforms and bounds: `world_matrix`, `bounds`, `object_bounds`,
  `scene_bounds`, `to_parent`;
- selection: `editable`, `selection_roots`, `selection_frame`,
  `selection_target`, `marquee`, `lasso`, `hit`, `hit_node`;
- edits returned as operations or nodes: `translate`, `group`, `ungroup`,
  `scale`, `rotate`, `resize_from_handle`, `move_line_endpoint`, `align`,
  `align_to_frame`, `distribute`, `arrange`, `erase_nodes`, `erase_ink`;
- `layer_rows` for a layers panel and `snap_targets` with
  `Snapping::snap_move` for grid and smart-guide snapping.

Text boxes are laid out with a `TextMeasure` by `text::layout_node`, and
that one box is the text policy for picking, bounds and painting. Lines
wrap only at an explicit `text_layout.width`; otherwise the box is as wide
as the widest line plus 0.06 em padding on each side, whatever the stored
transform width says. Center and right alignment place lines inside that
box, and rotation stays about the transform's center. Inline spans that
change weight or style are measured with their own font through
`TextMeasure::styled_width`. `EstimateMeasure` assumes 0.6 em per
character, which is enough for tests and headless tools; a renderer should
pass its own shaper so bounds and picking match what it draws.
`Camera` maps between view and scene coordinates for fit and zoom.

```rust
use rndr_canvas::*;

let store = MemoryStore::new();
let doc = store.create(CreateRequest {
    id: "board".into(),
    title: "Board".into(),
    scene: Scene::default(),
})?;
let note = Node::new(
    "note",
    Content::Shape {
        shape: ShapeKind::Rectangle,
        fill: "#ffd166".into(),
        stroke: "transparent".into(),
        stroke_width: 0.0,
        line: None,
    },
    Transform { x: 10.0, y: 10.0, width: 120.0, height: 80.0, rotation: 0.0 },
);
let done = store.transact("board", Transaction {
    id: "t1".into(),
    expected_revision: doc.revision,
    label: "Add note".into(),
    operations: vec![Operation::put(note)],
})?;
let index = SceneIndex::new(&done.document.scene.nodes);
assert!(index.hit(Vec2::new(50.0, 50.0), 0.0).is_some());
```

## Differences from Medousa Create

- Medousa's AI proposals, jobs, visual context and code handoff are not
  included; the store keeps only documents, history, receipts and assets.
- Store records are this crate's own format. Scene and document JSON is
  shared with Medousa; the record wrapper around them is not.
- Medousa's legacy five-point "arrow" ink is ink in this model. Call
  `upgrade_legacy_arrows` when loading Medousa documents to rewrite exactly
  that pattern (the same check as Medousa's `lineGeometry`) as line nodes
  with an end arrow; nothing else recognizes it.
- Partial ink erasing removes the points the eraser touches and splits
  the stroke there; it does not cut segments between points.
- Lasso selection takes ink when at least half its points are inside the
  loop, and other nodes when their bounds are entirely inside.

## Tests

`tests/fixtures` holds two scenes copied from Medousa's
`tests/fixtures/creative`, used to check lossless round-trips.

```sh
cargo test -p rndr_canvas
```
