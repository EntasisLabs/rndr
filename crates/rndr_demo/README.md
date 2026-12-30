# rndr_demo

Six short films, drawn live by rndr as you watch. Every shape, material, sign and note of
music is made in code when a film starts. The people are built by
[`rndr_character`](../rndr_character), from the CC0 body data that comes with it.

```sh
cargo run --release -p rndr_demo
```

That opens the cinema. Choose a poster and press **Watch**. The arrows go through the
programme, Space starts and stops, and Escape goes back.

| | |
| --- | --- |
| ![First Light](../../docs/images/demo/first-light.jpg) **First Light.** A boat, a lake, and the ring the sun rises through. Terrain, fog and water from `rndr_motion`. | ![Movement](../../docs/images/demo/movement.jpg) **Movement.** A watch puts itself together. Its gears are drawn as sketches and pulled into solids. |
| ![After Rain](../../docs/images/demo/after-rain.jpg) **After Rain.** A street where every sign is a live 2D canvas, with people from `rndr_character`. | ![Interface](../../docs/images/demo/interface.jpg) **Interface.** Seven `rndr_kit` apps run at once, each on a sheet of glass. |
| ![Paper Sea](../../docs/images/demo/paper-sea.jpg) **Paper Sea.** A boat meets something very large. Only paths and gradients of `rndr_paint`. | ![Stardust](../../docs/images/demo/stardust.jpg) **Stardust.** Eleven thousand stars make a galaxy, and then a name. |

## Take one with you

```sh
# The best picture of a film, or the one at a time.
cargo run --release -p rndr_demo -- after-rain --still street.png
cargo run --release -p rndr_demo -- after-rain --still street.png --from 23 --size 3840x2160

# The whole film with its music, or a part of it. This needs ffmpeg.
cargo run --release -p rndr_demo -- movement --video movement.mp4 --fps 60
cargo run --release -p rndr_demo -- movement --video part.mp4 --from 8 --to 12
```

A picture depends only on its time, so a video comes out the same on a slow computer. It
takes longer there, and that is all.

## Make one

A film is a [`Film`]: it is given a time, and says what the scene is then. It can draw over
the scene as well, or leave the scene empty and only draw. Its [`Title`] goes into
[`PROGRAMME`], with a function that writes its music into a [`Score`].

[`Film`]: src/film.rs
[`Title`]: src/film.rs
[`PROGRAMME`]: src/films.rs
[`Score`]: src/score.rs

Where to look for how something is done:

| To see | Read |
| --- | --- |
| A running app shown in a 3D scene, with `Frame::into_scene` | [`films/interface.rs`](src/films/interface.rs) |
| Live canvases on walls, wet ground, people who walk | [`films/after_rain.rs`](src/films/after_rain.rs) |
| Parts drawn as sketches, and light for metal | [`films/movement.rs`](src/films/movement.rs) |
| Terrain, fog and a sun that rises | [`films/first_light.rs`](src/films/first_light.rs) |
| A picture in layers with nothing but a canvas | [`films/paper_sea.rs`](src/films/paper_sea.rs) |
| Thousands of points that go from one shape to another | [`films/stardust.rs`](src/films/stardust.rs) |
| A picture that fills the window, with controls over it | [`cinema.rs`](src/cinema.rs) |
| Video with sound from any scene | [`tape.rs`](src/tape.rs) |
