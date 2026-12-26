# Pane workspace

`rndr_ui::panes` tiles tabbed panes. `PaneTree` is the host's model: a tree of splits (axis, ratio, two children) with panes at the leaves, each holding tabs and a selected tab. `Workspace` draws it as nested [`SplitSash`](split-sash.md)es with a [`TabStrip`](tab-strip.md) per pane.

These checks are headless. They do not certify a platform screen reader, a physical keyboard, or a native window.

## The model

`PaneTree` is plain data: clone it, compare it, store it. Every edit returns a new tree, or `None` when it would change nothing or break the layout:

| Edit | Effect |
| --- | --- |
| `split(tab, beside, direction)` | Moves `tab` into a new pane on that side of `beside`. Splitting a one-tab pane by its own tab is refused. |
| `move_tab(tab, to, target, place)` | Moves `tab` into another pane and shows it there. |
| `reorder(tab, target, place)` | Reorders inside a pane. |
| `select(tab)` | Shows `tab` in its pane. |
| `close_tab(tab)` | Removes `tab`. The last tab of the last pane is refused. |
| `set_ratio(split, ratio)` | Clamped to `0.05..=0.95`. |

A pane emptied by a move, split or close collapses: its sibling takes the split's place.

## Mount

`Workspace::mount(world, parent, id, props, &tree, active)` draws `tree` with pane `active` highlighted. When the tree's shape is unchanged (ratios only), strips and sashes are updated in place. A different shape rebuilds them.

`WorkspaceProps::fill` sets every pane's fill; `hide_single_tab` hides a pane's tab bar while it has one tab.

## Live views

`WorkspaceHandle::view(tab)` is one stable entity per tab. Mount the tab's content there once. When the tab moves to another pane or a new split, or the layout is rebuilt or maximized, that same entity is moved, not recreated, so a running session keeps its state. A closed tab's view is despawned with it.

## Events

`WorkspaceEvent` arrives the frame after the gesture that caused it:

| Kind | Meaning |
| --- | --- |
| `Changed(tree)` | A drag onto a pane or its edge, a reorder, a selection or a sash resize, applied to the tree last mounted. Mount it to accept. |
| `Activated { pane, tab }` | A tab was chosen, or focus moved to a pane. |
| `CloseRequested { tab }` | Apply `close_tab` when the host agrees. |

While a tab is dragged over a pane, an accent cue shows where it would land: the half on that side for an edge split, or the whole pane for a move.

## Keyboard

`focus_neighbor(direction)` focuses the nearest pane on that side of the active one, by laid-out geometry, and reports `Activated`. `toggle_maximize(pane)` fills the workspace with one pane and restores the layout; other views stay alive, hidden. Bind both to keys with a `Keymap`; the `workspace_panes` example uses Cmd/Ctrl+Alt+arrows and Cmd/Ctrl+Shift+Enter.

## Run

```sh
cargo test -p rndr_ui --test all workspace_panes::
cargo run -p rndr --example workspace_panes --features ui
```
