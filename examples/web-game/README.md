# A game in a browser

Plays a scene of the motion editor on a web page, as **Export game** does in a
window:

```text
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.128 --locked
examples/web-game/build.sh SCENE.motion.json FOLDER "Title"
python3 -m http.server -d FOLDER 8000
```

It also needs `clang` and `llvm-ar`, for the C library that reads FBX files. On a
Mac, Apple's own clang can't make wasm: `brew install llvm`, and put its `bin` first
in `PATH`.

`FOLDER` then has everything, and can go on any web server with `https`. Opened as a
file it doesn't work, because a browser loads no wasm that way. The scene can be one
that the editor saved, and is played as its first character, or the
`game.motion.json` of an exported game, which says who is played.

- **Size**: about 25 MB, or 11.5 MB when the server compresses it, and the scene on
  top of that.
- **Browsers**: it needs WebGPU, and says so when there is none. WebGL2 isn't enough,
  since the bones of characters are in storage buffers there.
- **Keys**: a keyboard and a mouse, or a gamepad. There are no controls for touch.
- **Sound**: from the first key or click on. A browser is silent before that.
