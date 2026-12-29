# rndr_motion

3D scenes for rndr, with live 2D canvases on their surfaces. It isn't on crates.io yet.

![A street at night where every sign is a live canvas](https://raw.githubusercontent.com/EntasisLabs/rndr/main/docs/images/demo/after-rain.jpg)

A scene is plain data: a camera, light, and shapes. A shape can carry an ordinary
recorded canvas, and a click on it finds its way back to a point of that canvas.

```rust
use rndr_motion::{Cube, Face, Scene3d};

let mut scene = Scene3d::default();
scene.cubes.push(Cube::default());
scene.camera.yaw = 0.0;
scene.camera.pitch = 0.0;
let hit = scene.pick([0.5, 0.5], 1.0).unwrap();
assert_eq!(hit.face, Face::Front);
```

| | |
| --- | --- |
| `Scene3d` | What there is to see at a moment: camera, sky, fog, lamps, terrain, water and shapes |
| `Form`, `Sketch` | Flat drawings pulled thick or spun round, with holes and round edges |
| `Design` | A solid in steps, as in a CAD program: pull, cut, bevel, sweep, loft, mirror |
| `Model` | A glTF or FBX file with its bones and animations |
| `Document`, `Project` | Named objects with keyframes, and undo for changes to them |
| `Play` | Walking around in a document as one of its characters, with goals, enemies and talk |
| `Viewport` | Draws a scene in a window or an export |

| Feature | Default | Enables |
| --- | --- | --- |
| `viewport` | On | Drawing. Without it the crate has no GPU: scenes, documents and picking still work |
| `design` | Off | Making the solids of a `Design`. Those that are made show without it |
| `print` | Off | Cutting holes, checks, and 3MF and STL files for a 3D printer |

[`rndr_motion_ui`](../rndr_motion_ui) is the studio to make scenes in,
[`rndr_game`](../rndr_game) makes games of them in a few lines, and
[`rndr_demo`](../rndr_demo) has films to learn from.
