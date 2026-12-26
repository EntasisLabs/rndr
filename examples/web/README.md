# web-hello: rndr in a browser

One canvas drawn by rndr, built for `wasm32-unknown-unknown`. The same crate
runs natively with `cargo run -p web-hello`.

## Build and serve

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <the Cargo.lock version> --locked

scripts/web-build.sh            # WebGPU build, into examples/web/pkg
WEBGL=1 scripts/web-build.sh    # WebGPU-then-WebGL2 build, into examples/web/pkg/webgl
python3 -m http.server -d examples/web 8000
```

`index.html` loads `pkg/` when the browser has a WebGPU adapter and
`pkg/webgl/` when it has none. The status line under the canvas names the
demo, the backend that took the canvas (WebGPU or WebGL2) and the build.

| Query | Effect |
| --- | --- |
| `?demo=fx` | The effects showcase instead of the hello app |
| `?backend=webgl` | Skip WebGPU and draw with the WebGL2 build |

## The demos

- **hello** (`src/lib.rs`): decorated cards that spring on click, a
  selectable label, a text field and a link.
- **fx** (`src/fx.rs`, `?demo=fx`, natively `cargo run -p web-hello -- --fx`):
  the 3D turns and pattern wipes, driven by a clock so it needs no input.
  - A card that flips: two faces back to back, each a `Perspective` with
    `Backface::Hidden`, animated with `Prop::RotateY`.
  - A split-flap counter: each digit's upper flap falls about its bottom edge
    and the lower flap lands about its top edge (`Prop::RotateX`, origin
    `[0.5, 1.0]` and `[0.5, 0.0]`), each half clipped by its box.
  - Six panels wiping out and back with each `WipePattern`
    (`filter::Wipe`, `Prop::Wipe`).

## Screenshots: `scripts/web-snap.mjs`

`scripts/web-snap.mjs` serves this directory, loads the page in the
pre-installed headless Chromium (Playwright), waits, and writes PNGs of the
canvas. It prints one JSON line with the backend the page reported, the build
it loaded, console errors and the files written.

```sh
node scripts/web-snap.mjs --demo fx --wait 2500 --out local-captures/fx.png
node scripts/web-snap.mjs --demo fx --backend webgl --out local-captures/fx-gl.png
node scripts/web-snap.mjs --demo fx --sequence 12 --interval 120 --out local-captures/fx
node scripts/web-snap.mjs --build --demo fx      # run scripts/web-build.sh first
node scripts/web-snap.mjs --help
```

`--backend webgpu` (the default) launches Chromium with WebGPU on
SwiftShader's Vulkan (`--enable-unsafe-webgpu --enable-features=Vulkan
--use-vulkan=swiftshader --use-angle=swiftshader`), so it runs on a machine
without a GPU. With `--enable-unsafe-webgpu` alone, headless Chromium has an
adapter but the frames never reach the screenshot. `--backend webgl` launches
it with WebGPU off, so the page takes its WebGL2 fallback.

Sequence mode writes `NAME-000.png`, `NAME-001.png`, ... `--interval`
milliseconds apart in wall-clock time. On SwiftShader one screenshot of the fx
demo takes about 3.5 seconds, so frames land later than asked; the JSON line
lists when each was taken (`times`). Playwright's fake clock would give exact
page times, but its screenshots then wait on animation frames that never
come.

Known gap: in headless Chromium on SwiftShader the WebGL2 build takes a
`webgl2` context on the canvas but nothing appears in screenshots, for the
hello app and the fx demo alike, with no error in the console. The WebGPU
build renders there. WebGL2 on a real GPU is untested from this container.
