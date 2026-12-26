# rndr_space

A spatial view for RNDR: strands of light and points you can choose, seen
through a camera you can turn and travel with. It can be a sphere you pass
into, or an open network.

You own what things mean. The scene is ids, positions and colors; the view
gives back the id that was chosen. The crate owns the camera, the picking, the
keyboard and accessibility, and the drawing.

```rust
use rndr_core::App;
use rndr_space::{Point, Route, Scene, SpacePlugin, SpaceView, Strand};

let mut app = App::new();
app.add_plugin(SpacePlugin);
// With the `gpu` feature: app.add_plugin(rndr_space::gpu::SpaceRenderer);

let scene = Scene::new(
    [Strand::link("a-b", "a", "b").bow([0.0, -0.3, 0.0])],
    [
        Point::at("a", [-0.6, 0.0, 0.0]).named("Mill"),
        Point::at("b", [0.6, 0.2, -0.3]).named("Ridge"),
    ],
)
.expect("ids are unique and links end at points");
let route = Route::suiting(&scene);
let space = SpaceView::spawn(app.world_mut(), "Stations", scene, route);

// Later, in a `Schedule::Update` system:
if let Some(view) = app.world_mut().get_mut::<SpaceView>(space.view) {
    view.choose("a"); // fly there, as a click does
    for id in view.take_chosen() {
        println!("open {id}");
    }
}
```

`space.view` is an ordinary entity: parent it and lay it out like any other.
Put cards and controls beside it, not inside it, and they keep their own
clicks and scrolling.

## What's in it

- `Scene`: strands and points by id, checked when made. A point can sit
  anywhere along a strand, and stays there as the strand sways. Add a `Shell`
  to weave a sphere around it all.
- `Route` and `Travel`: where the camera rests outside and inside, and where
  it is between. Every move can be turned around partway.
- `SpaceView`: the component. `set_scene` changes the data in place and keeps
  the focus when its id is still there. `show` starts over with another scene.
- `Frame`: one moment, projected. Use it alone to project and pick with no
  view, window or GPU.
- `place_labels`: where your own labels go, clear of each other, of strands
  and of anything you name. A label chooses its point.

Scroll or pinch to travel, drag to turn, click to choose. With the keyboard:
arrows, Enter, Escape to go back, and Space to pause. Reduced motion turns
flights into cuts and stops the sway. Nothing is redrawn once nothing moves.

## Features

There are none by default, and nothing in the default build draws. `gpu` adds
`gpu::SpaceRenderer`, which draws through `rndr_render`. A device that can't
draw a scene says so in `SpaceView::picture`, and the points still work.

## Example

```sh
cargo run -p space-orb
cargo run -p space-orb -- --stations
```
