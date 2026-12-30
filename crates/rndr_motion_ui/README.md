# rndr_motion_ui

The studio for [`rndr_motion`](../rndr_motion): build a scene, animate it, play it as a
game, and share it as a game or a video. It isn't on crates.io yet.

```sh
cargo run --release -p rndr_motion_ui
cargo run --release -p rndr_motion_ui -- level.motion.json
```

![The studio with a scene open](https://raw.githubusercontent.com/EntasisLabs/rndr/main/docs/images/studio.jpg)

- **Build** says where things are for good. Pull something out of the library into the
  view, or make a shape of your own: draw it, pull it, round its edges, cut holes.
- **Animate** says where things are at a moment. Go to a time, move something, and it goes
  there from where it was. Characters are posed by pulling on a hand or a foot.
- **Play** tries the scene as a game.
- **Share** makes a game or a video of it.
- **HUD** is what shows over a game. It can be a file of its own: see [HUDS.md](HUDS.md).

A model (`.glb`, `.gltf`, `.fbx`, `.vrm`), a sound or a scene can be dropped on the window.

The [`Editor`](src/lib.rs) is an ordinary `rndr_kit` screen, so an application can have it
as a part of itself. The player and the HUD come without the editor: turn off the default
features.
