# rndr_graph

Node-link graphs for rndr: a force-directed layout that runs headlessly,
painted with `rndr_paint` on a surface you pan, zoom and drag nodes around in.

Not yet published; it ships with the workspace and its API may still move.

What a node or edge means is the host's. It supplies each node's label,
shape, radius, mass and colors and each edge's rest length, pull and look,
and reads selections and activations back.

```rust
use rndr_core::Color;
use rndr_graph::{view, Bend, Edge, EdgeStyle, Graph, GraphView, Node, NodeStyle, Shape};

let style = NodeStyle {
    fill: Color::rgb(0.25, 0.18, 0.4),
    stroke: Color::rgb(0.7, 0.6, 0.95),
    glow: Color::rgba(0.6, 0.5, 0.9, 0.5),
};
let session = |id: &str| Node {
    id: id.into(),
    label: id.into(),
    shape: Shape::Circle,
    radius: 14.0,
    mass: 2.9,
    style,
    seed: None,
};
let graph = Graph {
    nodes: vec![session("a"), session("b")],
    edges: vec![Edge {
        from: "a".into(),
        to: "b".into(),
        distance: 120.0,
        strength: 0.3,
        while_dragging: 1.0,
        style: EdgeStyle {
            color: Color::rgba(0.6, 0.62, 0.7, 0.4),
            width: 1.2,
            dash: Vec::new(),
            bend: Bend::Fixed(8.0),
        },
    }],
};
// With a SurfaceSlot { id: 9 } laid out where the graph belongs:
view::install(world, GraphView::new(graph, 9));
app.add_system_front(Schedule::Input, view::take_wheel);
app.add_system(Schedule::Update, |world: &mut World| {
    view::update(world);
    if let Some(v) = world.resource_mut::<GraphView>() {
        for id in v.take_activated() {
            // open it
        }
    }
});
```

## Pieces

- `layout::ForceLayout` knows only ids, radii, masses and link numbers. One
  `tick` is a step at about 60 a second; it returns `false` once asleep.
  `set_graph` keeps positions and pins by id, `pin`/`unpin` hold a node, and
  `restart` warms it again.
- `model` is what is drawn: `Graph`, `Node`, `Edge`, `Shape`, `Bend`.
- `scene` is geometry in content points: `edge_control`, `shape_points`,
  `hit`, `bounds`.
- `paint::paint_graph` records a laid-out graph into a `Canvas` under the
  camera the caller sets, skipping what is off screen.
- `view::GraphView` is the interactive resource on an
  `rndr_paint::pan_zoom` surface.

## Interaction

| Input | Effect |
| --- | --- |
| Drag a node | Pins it under the pointer and selects it; released, the layout takes it again |
| Drag empty space | Pans and clears the selection |
| Wheel, two-finger pan | Pans |
| Primary key + wheel, pinch | Zooms about the pointer |
| Hover or select | Fades in the node's neighborhood over 150 ms |
| Double press | Queues the node for `take_activated` |
| Arrow keys (graph focused) | Select the nearest node that way |
| Home / End | Select the first / last node |
| Enter, Space, assistive Click | Queue the selected node for `take_activated` |
| Escape | Clear the selection |

The slot is a focusable group named by `GraphView::access_name`; each node
is published as a list item named by its label and connection count, and
the selected node is the focused one while the graph has focus. A ring
marks it while the keyboard focus indicator shows.

The first time the layout settles the view glides to fit the graph; `fit`
does it again and `reveal` centers a node. Under reduced motion glides and
fades jump.

## Current boundaries

- Assistive technology can read and activate nodes and follows the
  keyboard's node, but cannot move focus to a node directly; it moves
  through the graph with the arrow keys like everyone else.
- Repulsion is reckoned within neighboring grid cells, which suits graphs of
  a few hundred nodes; larger graphs want a coarser cell or a quadtree.
- Labels render beside nodes when zoomed in, or for the hovered, selected
  and focused nodes; there is no label collision avoidance.

Run `cargo run -p graph-map` for a sample context map, or
`cargo run -p graph-map -- --export map.png [--focus]` for a capture.
