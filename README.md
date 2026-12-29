# rndr

[![Six short films made with rndr: a sunrise over a lake, a watch, a street after rain, apps on glass, a paper sea and a galaxy](docs/images/demo/reel.webp)](crates/rndr_demo/README.md)

**A native desktop application toolkit for Rust, built around an application-owned world.**

Build interfaces from entities and components, compose them with retained semantic UI,
and render text, images and vector graphics through a GPU-backed desktop window.
The same core can run without a window or GPU for application logic, layout and tests.

rndr brings UI, document editing and desktop integration into one explicit frame
lifecycle. The application owns its state; components express behavior; the renderer
presents the result. There is no third-party ECS or external layout engine.

Everything above comes from one Rust program that draws it as you watch. The scenes, their
materials and their music are all made in code. Open it yourself:

```sh
cargo run --release -p rndr_demo
```

| | | |
| --- | --- | --- |
| ![A boat on a lake as the sun rises through a ring](docs/images/demo/first-light.jpg) | ![The gears of a watch](docs/images/demo/movement.jpg) | ![A street at night with neon signs](docs/images/demo/after-rain.jpg) |
| **First Light**<br>Terrain, mist, light and water | **Movement**<br>Solids drawn and cut in code | **After Rain**<br>Live 2D canvases on 3D walls |
| ![Seven apps on sheets of glass](docs/images/demo/interface.jpg) | ![A paper whale leaps over a boat](docs/images/demo/paper-sea.jpg) | ![A galaxy and a ringed planet](docs/images/demo/stardust.jpg) |
| **Interface**<br>Seven real apps, all running | **Paper Sea**<br>Only the 2D canvas | **Stardust**<br>Eleven thousand points of light |

[How they are made](crates/rndr_demo/README.md), and how to save one as a picture or a video.

## What you can build

- **Desktop tools and workspaces.** Compose themed controls, toolbars, lists, trees,
  data tables, property inspectors, scroll regions and resizable panes. Opt-in
  list and tree reorder drags a row onto another; file drop stays a path transfer.
- **Document and content interfaces.** Display streaming Markdown, embed host-owned
  controls in Markdown, edit source-backed text, or work with a structured document
  tree with typed transactions and its own undo history.
- **Launchers and background utilities.** Combine command palettes, global shortcuts,
  tray menus, hidden windows, asynchronous tasks and bounded streaming feeds.
- **Graphics and embedded surfaces.** Draw paths, images and layers, build pan/zoom
  scenes, or embed a PTY-backed terminal without making it a core dependency.
- **3D scenes, films and games.** Build and animate a scene in the studio, put live
  canvases on its walls, make its people, and turn it into a game or a video. These
  crates are newer and [not published yet](#3d-animation-and-games).

These are working capabilities with examples, not a claim that every component,
platform or editing path is production-certified. See [status and boundaries](#status-and-boundaries).

### 3D, animation and games

| | |
| --- | --- |
| ![The studio: a library, a level with coins and a goal, and its sky](docs/images/studio.jpg) | ![Someone made with rndr_character](docs/images/person.jpg) |
| **The studio.** Build a scene, animate it, play it and share it.<br>`cargo run --release -p rndr_motion_ui` | **People.** A build, a face, hair and clothes, with bones and moves, as a `.glb`.<br>[`rndr_character`](crates/rndr_character/README.md) |

A game can be a few lines over a level, with a hero, enemies, a HUD, sounds and gamepads:

```sh
cargo run --release -p rndr_game --example co_op_brawl   # two friends against waves of thugs
cargo run --release -p rndr_game --example five_games    # five genres, and what their HUDs can be
```

These crates aren't on crates.io yet. Depend on them from git, and expect them to change.
Start with [`rndr_game`](crates/rndr_game/README.md) for a game,
[`rndr_motion`](crates/rndr_motion/README.md) for a scene in an application, or
[`rndr_animation`](crates/rndr_animation/README.md) for drawn cutscenes.

### Glass components and effects

![A glass workspace built from rndr::ui components: sidebar, segmented control, skeleton lines and a composer over a live backdrop](docs/images/workspace-glass.png)

`rndr::ui` ships a set of glass-ready components: `Sidebar`, `SegmentedControl`,
`Composer`, `RadioGroup`, `Accordion`, `ComboBox`, `HoverCard`, `ToastStack`,
`Badge`, `Keybind`, progress bars and rings, `Spinner` and `Skeleton`. On a glass
surface they refract the live backdrop through a rounded slab with a lit rim and
a cast shadow. Neighbouring glass can merge, and corners can use continuous
(squircle) smoothing. In high contrast, or with the `Transparency::Reduced`
resource, the same tree falls back to opaque surfaces.

| | |
| --- | --- |
| ![Radio group and accordion on glass](docs/images/choices.png) | ![Badges, keybinds and separators, glass and solid](docs/images/display-pieces.png) |
| ![Progress bars, rings and shimmering skeletons, glass and solid](docs/images/feedback.png) | ![Mesh gradient with grain, and a glowing button](docs/images/effects.png) |
| ![Combobox, hover card and stacked toasts](docs/images/overlays.png) | ![The workspace with reduced transparency](docs/images/workspace-reduced.png) |

Filters compose in order on a node's own pixels (`Filters`) or on whatever is
behind it (`BackdropFilters`): duotone, halftone, Bayer dither, pixelate, CRT
scanlines, chromatic aberration, desaturate and tint. Patterns are anchored to
the node and follow its rounded corners.
A `Wipe` cuts a node and its children away along a linear edge, blinds, barn
doors, an iris, a clock hand or a two-phase checkerboard, with an antialiased
edge as soft as you ask, measured in points on the node so it moves and scales
with it; `Dissolve` breaks it up in fine noise. Both work under WebGL2.

![The same card through each filter, a duotone-then-halftone chain, and a CRT backdrop panel](docs/images/filters.png)

The workspace at the top of this section is a handful of mounts. The host owns selection and decides
what each event means:

```rust
use rndr::ui::{
    controls::HostIntent,
    selection::{OptionId, SelectOption, SelectionProps},
    Composer, SegmentedControl, Sidebar, SidebarItem, SidebarProps, SidebarSection, UiId,
};
use rndr::Icon;

let items = vec![
    SidebarItem::new(UiId(1), "Home", HostIntent::Command(1)).icon(Icon::House),
    SidebarItem::new(UiId(2), "Projects", HostIntent::Command(2)).icon(Icon::Folder),
];
Sidebar::mount(world, row, UiId(10), SidebarProps {
    sections: vec![SidebarSection::new(items)],
    selected: Some(UiId(1)),
    ..SidebarProps::new("Workspace")
})?;
SegmentedControl::mount(
    world, main, UiId(30), SelectionProps::new("Mode"),
    &[SelectOption::new(1, "Chat"), SelectOption::new(2, "Work")],
    Some(OptionId(1)),
)?;
Composer::mount(world, main, UiId(50), "Message", "Message…")?;
// Each frame: read `SelectionChange` and `ComposerSubmitted` events and remount
// the control with the accepted value.
```

```sh
cargo run -p rndr --example workspace_mock --features ui   # the workspace above
cargo run -p rndr --example choices --features ui          # radio groups, accordion
cargo run -p rndr --example feedback --features ui         # progress, spinner, skeleton
cargo run -p rndr --example fx_gallery --features ui       # glow, shimmer, grain, mesh gradient
```

Each of these examples also takes `--capture out.png` to render headless pixels.

## Start here

Work from this checkout for the current integrated toolkit. Rust **1.95 or newer**
is required; the repository follows the stable toolchain.

```sh
git clone https://github.com/EntasisLabs/rndr.git
cd rndr

# Six short films, in a cinema.
cargo run --release -p rndr_demo

# A minimal native window.
cargo run -p idle

# An offline starter with settings and cancellable local work.
cargo run -p desktop -- --memory

# A searchable command palette with a virtualized list.
cargo run -p palette

# Semantic controls, themes and layout.
cargo run -p rndr --example ui_gallery --features observe

# A declarative screen: a struct, a view and an action enum.
cargo run -p rndr_kit --example todo
```

The desktop stack uses winit and wgpu. Default features enable Parley text shaping,
AccessKit accessibility, global hotkeys and tray integration. Linux builds need the
native development libraries used by winit/wgpu and fontconfig; the repository's
[CI configuration](.github/workflows/ci.yml) records the build packages. Runtime
capabilities also depend on the desktop session and available graphics backend.

**Release 0.9.1** publishes twenty crates, in order: `rndr_core`, `rndr-flow`,
`rndr_paint`, `rndr_std`, `rndr_term`, `rndr_ui`, `rndr_app`, `rndr_liquid`,
`rndr_chart`, `rndr_liquid_ui`, `rndr_canvas`, `rndr_canvas_ui`, `rndr_render`,
`rndr_media`, `rndr_graph`, `rndr_view`, `rndr_markdown`, `rndr_markdown_ui`,
`rndr_browser`, and `rndr`. Optional facade features `ui`,
`observe`, `capture`, `browser`, `media`, `chart`, `liquid`, `canvas`, and `webgl` are off by
default. `rndr-flow` is a separate optional dependency (no facade feature).
Examples, including Desktop Workshop, `source-session`, `titlebar`, and
`lifecycle`, stay `publish = false`. This is a 0.y release, not a 1.0 stability
promise. See [package policy](docs/ui-status.md#package-policy).

### A small application

The desktop facade exposes the core world, paint and native runner:

```rust,no_run
use rndr::{
    run, App, Color, Label, Layout, LogicalSize, Schedule, WindowConfig,
};

fn setup(world: &mut rndr::World) {
    world.spawn((
        Layout { padding: 24.0, ..Layout::column() },
        Color::rgb(0.12, 0.13, 0.16),
        Label::new("Hello from rndr"),
    ));
}

fn main() {
    let mut app = App::new();
    app.world_mut().insert_resource(WindowConfig {
        title: "Hello, rndr".into(),
        size: LogicalSize::new(640.0, 480.0),
        ..WindowConfig::default()
    });
    app.add_system(Schedule::Startup, setup);
    run(app);
}
```

For higher-level components, enable the facade's **`ui` feature** and install
`rndr::ui::UiPlugin`. UI names stay explicitly scoped: `rndr::ui::controls::Button`
is a semantic control; the existing root `rndr::Button` remains the core API.
`UiPlugin` shares core interaction, focus and scrolling rather than installing a
second runtime. Start with the [UI composition guide](crates/rndr_ui/README.md).

## How it fits together

```text
Application state, systems and document authorities
                         |
          rndr_ui        |  semantic composition (optional)
                         v
                    rndr_core
          world / hierarchy / layout / input
          text / editing / events / tasks / feeds
                         |
                         v
                    rndr_paint
          quads + paths + images + layers
                         |
                         v
                    rndr_render
          native windows / text shaping / wgpu
```

| Crate | Responsibility |
| --- | --- |
| [`rndr`](crates/rndr) | Desktop facade and feature selection |
| [`rndr_core`](crates/rndr_core) | GPU-free ECS, hierarchy, layout, input, focus, text, document models, events and scheduling |
| [`rndr_ui`](crates/rndr_ui) | GPU-free semantic themes, controls, collections, data editors and document composition |
| [`rndr_view`](crates/rndr_view) | Typed view-tree projection onto `rndr_ui` widgets. Grapheme-free; grapheme-ui depends on this crate. |
| [`rndr_paint`](crates/rndr_paint) | World-to-paint projection, display operations and headless paint snapshots |
| [`rndr_render`](crates/rndr_render) | Native event loop, windows, text realization, GPU rendering and desktop integration |
| [`rndr_std`](crates/rndr_std) | Process-filesystem backend; core also supports an in-memory filesystem |
| [`rndr_liquid`](crates/rndr_liquid) | Headless Liquid Markdown grammar: component fences parsed to typed blocks |
| [`rndr_chart`](crates/rndr_chart) | Ten chart families laid out headlessly and painted with `rndr_paint` |
| [`rndr_liquid_ui`](crates/rndr_liquid_ui) | Liquid blocks mounted natively in markdown views, with a `LiquidHost` for app behavior |
| [`rndr_canvas`](crates/rndr_canvas) | Headless canvas documents: nodes, transactions, undo, geometry and storage; reads Medousa Create v3 scenes |
| [`rndr_canvas_ui`](crates/rndr_canvas_ui) | Paints and edits `rndr_canvas` documents: scene painter, editing tools (shapes, connected and curved arrows, pen, highlighter, laser, copy and paste), overlay, floating whiteboard controls (tool dock, style panel, context menu, dot grid, minimap, gliding camera), peer cursors and selections for collaboration, or a fixed toolbar, layers and inspector |
| [`rndr_kit`](crates/rndr_kit) | Declarative screens over `rndr_ui`: a struct, a view and an action enum. Not published yet |
| [`rndr_motion`](crates/rndr_motion) | 3D scenes with live canvases on their surfaces, keyframes, solids and play. Not published yet |
| [`rndr_motion_ui`](crates/rndr_motion_ui) | The studio to make them in, and the player and HUD of a game. Not published yet |
| [`rndr_game`](crates/rndr_game) | Small 3D games in a few lines, over `rndr_motion` and its editor. Not published yet |
| [`rndr_character`](crates/rndr_character) | People for games: build, face, clothes, bones and moves, as `.glb` files. Not published yet |
| [`rndr_pipeline`](crates/rndr_pipeline) | 3D assets without a window: sculpting, modeling, baking, materials and rigs. Not published yet |
| [`rndr_animation`](crates/rndr_animation) | Drawn animation and cutscenes: exposure sheets, parallax cameras, 2D rigs and subtitles. Not published yet |
| [`rndr_space`](crates/rndr_space) | Points and curves in 3D to look at, travel through and choose from. Not published yet |
| [`rndr_demo`](crates/rndr_demo) | Six short films made with all of this. Not published |
| [`rndr_term`](crates/rndr_term) | Optional embedded terminal: PTY, VT state and cell projection |
| [`rndr_media`](crates/rndr_media) | Optional native video and audio playback. Off by default. GStreamer on Linux, AVFoundation on macOS |
| [`rndr_browser`](crates/rndr_browser) | Optional embedded browser. Off by default. Publish-eligible and ordered before the facade. macOS WKWebView, Windows WebView2, and Linux WebKitGTK on X11 |

### One frame, explicit ownership

1. The platform writes input and viewport metrics in logical points.
2. `rndr_paint::frame` runs Startup once, then Input, Update, PostUpdate and Layout.
   Events emitted during Input are merged before Update reads them.
3. Paint projects the world into quads and a vector display list; Render systems run.
4. The native surface applies the display scale and presents the frame.

The renderer does not own hierarchy, document history or application state.
Headless tests drive the same core/frame path without opening a native window.
The desktop loop waits when idle and wakes for input, tasks, feeds and timers;
applications do not need a continuously polling render loop.

Source-backed and structured editing have **distinct document authorities**.
A source session owns source admission, revisions and history. A structured tree
owns typed transactions and tree history. Their disposable text projections do not
become a second undo authority, and structured editing is not Markdown serialization.

## Explore the examples

Run these from the repository root. Gallery `observe` builds make native observation
available, but observation still requires an explicit application-session opt-in.

| Explore | Command |
| --- | --- |
| Six short films, all made in code | `cargo run --release -p rndr_demo` |
| The studio for 3D scenes, animation and games | `cargo run --release -p rndr_motion_ui` |
| A co-op brawl for two | `cargo run --release -p rndr_game --example co_op_brawl` |
| Controls and themes | `cargo run -p rndr --example ui_gallery --features observe` |
| Declarative screens: todo list, dialog, toast with undo | `cargo run -p rndr_kit --example todo` |
| Declarative dashboard: a toolbar of icon buttons, cards, a dismissible callout and a sheet | `cargo run -p rndr_kit --example dashboard` |
| Declarative: 10,000 streamed rows, menus and shortcuts | `cargo run -p rndr_kit --example inbox` |
| Declarative form: errors, help and focus on submit | `cargo run -p rndr_kit --example signup` |
| Declarative combo boxes: type to filter a city, or name any typeface | `cargo run -p rndr_kit --example combo` |
| Declarative report filters: a two-handle price range and a month picker | `cargo run -p rndr_kit --example filters` |
| Declarative search field, multiple-choice tags and a find bar that counts matches | `cargo run -p rndr_kit --example search` |
| Declarative table the app sorts, with an inspector that edits the selected row | `cargo run -p rndr_kit --example people` |
| Declarative live prices over tokio, with skeletons and rolling figures | `cargo run -p rndr_kit --features tokio --example ticker` |
| Declarative menus, command palette, file dialogs, drag to reorder, file drops, and a sidebar beside a split | `cargo run -p rndr_kit --example notes` |
| Declarative file tree with its files in tabbed, splittable code editors, and diffs of their edits | `cargo run -p rndr_kit --example files` |
| Declarative date picker beside a day's plans, each with a colour well | `cargo run -p rndr_kit --example planner` |
| Declarative month of events and a week hour grid to drag them in | `cargo run -p rndr_kit --example calendar` |
| Declarative group chat with avatars and a message composer | `cargo run -p rndr_kit --example chat` |
| Declarative accordion of questions, one open at a time | `cargo run -p rndr_kit --example faq` |
| Split-flap departures, a ticket that flips over in perspective, pages that turn or wipe in | `cargo run -p rndr_kit --example departures` |
| Declarative image viewer with zoom and pan | `cargo run -p rndr_kit --example viewer` |
| Declarative team list with status badges, hover cards and shortcut chips | `cargo run -p rndr_kit --example badges` |
| Declarative preferences: settings sections, a row that pushes a page, shortcut recorders | `cargo run -p rndr_kit --example preferences` |
| Checkboxes and selection popups | `cargo run -p rndr --example selection_gallery --features observe` |
| Context, popup and app menus | `cargo run -p rndr --example menus` |
| Tables and property inspection | `cargo run -p rndr --example data_gallery --features observe` |
| Typed data-editor drafts | `cargo run -p rndr --example data_editors_gallery --features observe` |
| Virtualized collections | `cargo run -p rndr --example virtual_list_gallery --features observe` |
| Markdown with host-filled slots | `cargo run -p rndr --example markdown_gallery --features observe` |
| Structured document editing | `cargo run -p rndr --example structured_gallery --features observe` |
| Source-session editing host | `cargo run -p source-session` |
| Streaming Markdown | `cargo run -p stream` |
| File tree, split pane and editing | `cargo run -p expand` |
| Hidden overlay and global shortcut | `cargo run -p overlay` |
| Multiple windows and messages | `cargo run -p two-windows` |
| Custom titlebar, drag and resize | `cargo run -p titlebar` |
| Frosted investigation console | `cargo run -p investigation` |
| Single instance, incoming links and app icon | `cargo run -p lifecycle` |
| Embedded shell | `cargo run -p terminal` |
| Pan/zoom vector scene | `cargo run -p canvas-scene` |
| Glass workspace mock | `cargo run -p rndr --example workspace_mock --features ui` |
| Glass sidebar | `cargo run -p rndr --example sidebar --features ui` |
| Radio groups and accordions | `cargo run -p rndr --example choices --features ui` |
| Progress, spinners and skeletons | `cargo run -p rndr --example feedback --features ui` |
| Badges, keybinds and separators | `cargo run -p rndr --example display_pieces --features ui` |
| Combobox, hover cards and toasts | `cargo run -p rndr --example overlay_components --features ui` |
| Built-in effects | `cargo run -p rndr --example fx_gallery --features ui` |
| Staggered motion and rolling numbers | `cargo run -p rndr --example motion_choreo --features ui` |
| Floating surfaces under the scene light | `cargo run -p rndr --example overlay_components --features ui -- --lit` |
| Sequenced motion and a throwable puck | `cargo run -p rndr --example motion_sequence --features ui` |
| Drag, throw and snap: sheet, drawer, card toss | `cargo run -p rndr --example physics_sheet --features ui` |
| Pane dividers with detents and a terminal sheet | `cargo run -p rndr --example workspace_panes --features ui` |
| Gravity and strings, tuned live with `ui::tune` | `cargo run -p rndr --example physics_forces --features ui` |
| Coasting bodies that collide and bounce off walls | `cargo run -p rndr --example physics_bodies --features ui` |
| Blur-replace, dissolve and corner morphs | `cargo run -p rndr --example transitions --features ui` |
| Light-driven shadows and elevation | `cargo run -p rndr --example scene_light --features ui` |
| Avatars, shortcut recorders and text areas | `cargo run -p rndr --example people_and_forms --features ui` |
| Colour picker and colour well | `cargo run -p rndr --example color_picker --features ui` |
| Image zoom and pan | `cargo run -p rndr --example image_zoom --features ui` |
| Composable image filters | `cargo run -p rndr --example filter_gallery --features ui` |
| Tiled pane workspace | `cargo run -p rndr --example workspace_panes --features ui` |

## Features

The facade keeps optional integrations explicit:

| Feature | Default | Enables |
| --- | --- | --- |
| `parley` | On | Shaping, bidi, line breaking and glyph rasterization |
| `accesskit` | On | Native accessibility adapter; the core accessibility tree stays GPU-free |
| `hotkey` | On | System-wide shortcuts through the platform backend |
| `tray` | On | Menu-bar / notification-area integration |
| `menubar` | Off | Native app menu bar on macOS and Windows through `muda` (`set_app_menu`, `AppMenuPicked`). Linux and browsers have none; use `rndr_ui::menu` |
| `svg` | On | SVG and SVGZ decoding through `resvg` (`decode_svg`, `load_svg`; `load_image` accepts SVG). Text in an SVG must be converted to paths |
| `appearance` | On | Linux dark/light, accent and reduced-motion settings through the XDG desktop portal. Off leaves Linux on winit's theme only; macOS, Windows and browsers need no extra dependency |
| `ui` | Off | Semantic components under `rndr::ui` |
| `dialog` | Off | Native open/save dialogs |
| `notify` | Off | Present, dismiss, and a host-owned click token. Feature off returns unsupported. A click does not activate a window. Native cells stay unverified or unsupported |
| `term` | Off | Embedded terminal re-exports and PTY dependency |
| `browser` | Off | Embedded browser. Does not enable `dialog`. macOS WKWebView, Windows WebView2, and WebKitGTK on X11. WebKitGTK on Wayland, find, and script are unsupported. Native cells stay unverified |
| `observe` | Off | Explicitly opted-in live native-window observation |
| `capture` | Off | Deterministic headless frame sequences, a projective stage, and a post chain (depth of field, bloom, subpixel mask, tonemap). Does not enable `observe`. See [frame sequences](docs/frame-sequence.md) and [the stage](docs/stage.md) |
| `tokio` | Off | Feed producers on an application-provided Tokio runtime |
| `chart` | Off | `rndr_chart` under `rndr::chart` |
| `liquid` | Off | Liquid Markdown under `rndr::liquid` (grammar) and `rndr::liquid::ui` (native blocks, `LiquidHost`). Enables `chart`. Icons, slide visuals and styled-block fonts are not drawn yet; see [`rndr_liquid_ui`](crates/rndr_liquid_ui/README.md#current-limits) |
| `canvas` | Off | Canvas documents under `rndr::canvas` (model, history, geometry, storage) and `rndr::canvas::ui` (painter, editor, overlay, panels). Text editing is end-only and the app owns keyboard focus; see [`rndr_canvas_ui`](crates/rndr_canvas_ui/README.md#limits) |
| `webgl` | Off | On wasm32, try WebGL2 after WebGPU. Compiles `wgpu-core` into the wasm binary. Native backends are unchanged. See [In a browser](#in-a-browser) |

`--no-default-features` removes the default integrations, **not the desktop runner**.
Depend on `rndr_core` (and optionally `rndr_ui` / `rndr_paint`) when no window or GPU
is wanted. The default executor does not require Tokio.

### In a browser

`rndr_render` and `rndr` also build for `wasm32-unknown-unknown`. The app draws
into one canvas: the page's `<canvas id="rndr">`, or one appended to
`<body>`. The default build asks for WebGPU. Feature `webgl` tries WebGPU
first and WebGL2 second, then reports `GpuError::NoAdapter` when both fail.
GPU setup is asynchronous, frames come from `requestAnimationFrame`,
and background tasks run on the page's main thread between frames. Text uses
the bundled fonts, since a browser exposes no system fonts.

`webgl` is off by default because it compiles `wgpu-core` into the wasm
binary. On `wasm32` without atomics, `GpuEffect` does not require `Send`
(WebGL resources are `!Send` and `!Sync`); native code still requires `Send`
and does not require `Sync`. A wasm build with `+atomics` keeps `Send`, and
the WebGL backend does not build there. WebGL2 cannot run compute shaders or
storage textures. `Rgba16Float` targets depend on the half-float color
extension: glass draws without its blur pass when that is missing, and
`Stage::project` / `PostChain::apply` return `ExportError::Format`. MSAA is
used only when the format can store and resolve it, otherwise the frame is
one sample. Stencil path clips are skipped when the depth-stencil format is
not a render attachment; the layer still draws. Custom effects should ask
`EffectContext::can_render`, `supports_compute`, `supports_storage_textures`,
and `float_color_target` before creating those resources. Headless `Exporter`
has no canvas, so it cannot use WebGL2. Enable the feature with
`rndr = { version = "0.9.1", features = ["webgl"] }` or the same flag on
`rndr_render`. `scripts/web-build.sh` with `WEBGL=1` builds the browser
example that way.

`hotkey`, `tray`, `dialog` and `notify` compile to nothing on wasm32, so default
features build there. Copying from the app writes text, or HTML with a plain-text
fallback, to the browser clipboard. While a text field has focus, rndr focuses
a hidden `<textarea>` at the caret: keys still reach winit, composition becomes
IME preedit and commit, and the browser's `paste` event puts the other app's
plain text and HTML on the clipboard before the paste runs, without a permission
prompt. Tested in Chrome on Linux only; the bundled fonts have no CJK glyphs.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <version in Cargo.lock>
scripts/web-build.sh
python3 -m http.server -d examples/web 8000
```

Verified in Chrome 156 with WebGPU on a software adapter (SwiftShader), not on
a hardware GPU. Other browsers are untested.

## Status and boundaries

rndr is under active development. Implemented behavior, automated evidence and
native-platform acceptance are different things:

- **Semantic UI:** retained controls and collections share core focus/interaction.
  Uniform-height virtual lists are supported; not every collection is virtualized.
  See the [UI guide](crates/rndr_ui/README.md), [virtual-list contract](docs/virtual-list.md)
  and [integration status](docs/ui-status.md). Status documents also preserve earlier
  milestone boundaries; use the feature-specific guides for subsequent additions.
- **UI compositing:** `Opacity` and `Transform` (translate, scale, rotate about a
  pivot) apply to any laid-out entity and its subtree. The subtree is painted as
  one offscreen group and composited once; layout is unaffected and hit testing
  follows the transform. Positional gestures inside a transformed control (caret
  placement, slider drags) still read layout coordinates, a scaled group samples
  its unscaled raster, and foreign surfaces (webviews) are not transformed.
  `Blur(sigma)` blurs an entity's finished subtree (CSS `filter: blur()`), cut by
  its parent's clip. `BackdropBlur(sigma)` blurs what is already drawn behind an
  entity inside its largest corner radius (CSS `backdrop-filter: blur()`); the
  entity's fill then tints it, so a translucent fill reads as frosted glass. A
  transformed or faded panel blurs where it is drawn and fades with it. Each
  backdrop copies and blurs part of its target, and a target that can't be copied
  draws only the fill. Neither blurs the desktop behind a transparent window.
  `cargo run -p rndr --example ui_compositing -- out.png` renders headless pixels;
  `cargo run -p rndr --example blur --features parley` shows a sliding frosted panel.
- **3D turns:** `Perspective` (`rotate_x`, `rotate_y`, viewer `distance`, pivot
  `origin`, `Backface`) turns an entity and its subtree as a flat sheet seen in
  perspective. The group is baked flat in layout space and composited through
  `Perspective::homography` (then the entity's `Transform`) with a per-pixel
  divide, cut at the viewer plane and antialiased at its edges; nested turns
  compose like nested transforms (each card flattens, as CSS does without
  `preserve-3d`). A `Backface::Hidden` entity turned away draws nothing, so two
  back-to-back entities make a two-sided card. Opacity, blur, filters and the
  group's shadow apply to the flat group before the turn; the parent's clip cuts
  the turned result. The turned layer is sampled linearly without mipmaps, so very
  steep angles soften rather than shimmer, and glass or backdrop materials on the
  turned entity itself are not drawn.
- **Motion:** `rndr_core::motion` animates opacity, offset, scale, rotation, blur
  and backdrop blur with closed-form springs and tweens sampled at the frame time. Retargeting keeps
  velocity; enter/exit transitions keep an exiting entity until it settles;
  `LayoutMotion` glides position and size changes (children lay out at the final
  size and the entity's clip reveals them). `animate_color` blends fills, border
  and label colours in premultiplied OKLab. `play` runs a `Keyframes` track
  (linear, eased, spring and jump steps, delay, repeats, endless or alternating
  loops). `PressScale(0.97)` shrinks an element while a press on it is held.
  `scroll_to` and `scroll_by` glide a `Scroll` port; `ScrollPhysics` adds UIKit-style
  fling and rubber-banding to pointer drags (wheel scrolling is unchanged).
  `fly(from, to, anim)` starts `to` at `from`'s drawn position, size, fill and corners
  and moves it to its own layout. The desktop runner redraws while anything moves.
  Transitions can turn and wipe: `Transition::flip_x`, `flip_y`, `fold(Hinge, radians)`,
  `wipe(pattern)`, `blinds`, `iris`, `clock`, `barn` and `checker`; `replace` turns the
  incoming element in from the other side, and `motion::flip` turns two stacked faces of a
  card. A turned `Perspective` entity is hit where it is drawn, and a hidden backface facing
  away is not hit. Under reduced motion turns jump and wipes fade.
  Not yet: off-thread animation.
  `cargo run -p rndr --example motion_strip -- out.png` renders a frame strip;
  `cargo run -p rndr --example motion_depth --features parley` shows colour,
  size, keyframe and press motion in a window;
  `cargo run -p rndr --example scroll_motion --features parley` shows scrolling
  motion and flights.
- **Decorations:** `Corners` (per-corner radii), `Gradient` (linear at any angle,
  radial or conic, multi-stop), `Shadows` (outer and inset box shadows with offset, blur and
  spread), `BorderSides` (per-side widths, optional dash) and `BorderGradient` (a
  gradient border, optionally spinning) on any laid-out entity.
  They are drawn analytically on the quad pipeline, with no offscreen passes.
  `cargo run -p rndr --example decor_gallery -- out.png` renders a gallery.
- **Rounded and soft clips:** `ClipRounded` masks an entity and its subtree to its
  per-corner rounded rect, optionally with a feathered edge, in the quad shader.
  It applies to fills, decorations and text; images and canvas drawings keep the
  rectangular clip. Overlapping quads are masked one by one, so a lower layer can
  show through inside a feathered edge. Hit testing stays rectangular.
  `cargo run -p rndr --example svg_clip_gallery -- out.png` renders SVG icons and clips.
- **Layout options:** optional components extend `Layout` without changing it.
  `Align` sets main-axis `Justify` (start, center, end, space-between/around/evenly)
  and cross-axis `Items` (start, center, end, stretch); `AlignSelf` overrides per
  child. `Padding` gives per-side insets, `MaxSize` caps size (minimums win) and
  `AspectRatio` derives the free axis. `Absolute` children leave the stack, pin to
  any parent edges, scroll with content and paint and hit-test after in-flow
  siblings. `Wrap` breaks a row onto lines. Children are still clipped to their
  parent's rect, so an absolute child cannot overflow it.
  `cargo run -p rndr --example layout_gallery -- out.png` renders a gallery.
- **Grid, sticky and horizontal scroll:** `Grid` lays children out in `Track`
  columns (`Px`, `Fr`, `Auto`) with column and row gaps, filling rows in order;
  `GridSpan` takes several columns. `Sticky::top` / `Sticky::bottom` pin a child
  to the nearest vertically scrolling `Scroll` ancestor until its parent scrolls
  away, painting and hit-testing above in-flow siblings; with no such ancestor it
  stays in place. A `Scroll` row clamps and scrolls on X independently of Y, and
  Shift turns a vertical-only wheel horizontal. Scrollbars remain vertical only.
  `cargo run -p rndr --example grid_scroll_gallery -- out.png` renders a gallery.
- **Glass material:** add `Material::glass().thickness(8.0).bevel(12.0)
  .roughness(0.15).refractive_index(1.5)` alongside `Layout` and `Radius` on
  a regular node. Leave its fill transparent to see the material. The native
  compositor refracts preceding paint, evaluates Fresnel reflection against the
  optional world `LightEnvironment`, and draws foreground controls afterward.
  This slice supports axis-aligned rounded rectangles and samples the current
  compositing target, not the desktop or across isolated layers. Run
  `cargo run -p rndr --example ui_glass` to compare clear, index-matched, and
  frosted glass over scrollable detail. In `glass_settings`, Focus mode adds a
  soft backing behind its caption as separate foreground paint, without changing
  the material. Press **F10** to move the contour light and **F12** to
  compare the caption with and without its backing.
- **Built-in effects:** `fx::Glow`, `fx::Shimmer`, `fx::Grain`,
  `fx::MeshGradient`, `fx::Aurora` and `fx::Sparkles` go on any laid-out node
  like a colour, with no registration.
  A glow spreads behind the node (clipped by its parent, like a shadow); a mesh
  gradient fills it and a shimmer sweeps across it, under its children; grain
  covers the node and its children. They follow the node's `Radius`, and moving
  ones hold still under reduced motion. Run `cargo run -p rndr --example fx_gallery`.
- **GPU effects:** an `EffectSlot { id, data, backdrop, animated }` entity marks a
  laid-out box that an app-registered `GpuEffect` (in the `GpuEffects` resource)
  draws with wgpu, at the slot's place in paint order. The effect gets the device,
  queue, frame encoder, slot pixel rect, parent clip, scale, target format, sample
  count, frame time and four floats of data. Inside a faded or transformed group it
  draws into the group's layer, so the group's opacity and transform apply. With
  `backdrop` it also gets a copy of everything drawn before it in its target; inside
  a group that is only the group's own layer. `animated` keeps frames coming while
  the slot is shown. Each slot closes and reopens the current render pass, and a
  backdrop copies the whole target, so many slots per frame cost passes and copies.
  Native backdrops need a surface that allows copies; otherwise `backdrop()` is `None`.
  `cargo run -p rndr --example effect_gallery -- out.png` renders a glow and a frosted panel.
- **Live values:** a `Live<T>` (`f32`, `[f32; 2]`, `[f32; 4]` or `Color`) is a
  cloneable latest-wins handle any thread can `set`. `LiveOpacity`, `LiveOffset`,
  `LiveScale`, `LiveFill`, `LiveRect`, `LiveBlur`, `LiveTextColor`, `LiveBorder` and
  `LiveShadow` bind it to an entity's `Opacity`, `Transform`, fill, `Blur`, label colour,
  border colour or first shadow colour, and `LiveGradient` to a gradient's first and last
  stops, as is or through a motion `Spring`. A change wakes each
  visible window that draws the handle once until its next frame; equal values and
  hidden, minimized or fully covered windows do not wake. When a live value is the only reason for a frame the
  runner calls `rndr_paint::frame_live`, which skips Input, Update, PostUpdate and
  Layout, so text does not rewrap and siblings do not move. A `LiveText` string bound
  with `LiveLabel` reshapes only its label, inside the box layout already gave it; the
  next full frame measures the new text (`cargo run -p rndr --example live_text
  --features parley` drives a clock and colours from a thread). `LiveRect` moves and
  scales the laid-out box through `Transform`. In a headless CPU probe
  (`cargo test -p rndr_paint --release --test all -- live_cost:: --ignored --nocapture`)
  a live-only frame cost about a sixth of a full frame.
- **Video frames:** a `FrameSurface` is a cloneable latest-wins frame slot any
  thread can `push` a `VideoFrame` into: RGBA, BGRA or NV12 with BT.601/BT.709
  matrix and video/full range, tightly packed. Malformed frames are refused with a
  `FrameError` and the old frame stays. A `SurfaceView` draws the latest frame in
  its entity's box, contained, covered or stretched, optionally mirrored and with
  a corner radius, in paint order and inside clips and faded or transformed groups.
  A push wakes visible windows that draw the surface the same way `Live` values do,
  so a new frame repaints without layout. The renderer uploads each new frame once
  and converts NV12 on the GPU; frames are copied from CPU memory, not imported
  zero-copy. `stats()` counts frames pushed and shown.
  `cargo run -p rndr_render --example frame_surface` animates frames from a thread.
- **Video and audio playback:** with the `media` feature, `rndr::media::Player`
  plays a file or URL through the platform player (GStreamer on Linux,
  AVFoundation on macOS; other platforms report `PlayerState::Failed`). Video
  decodes into the player's `FrameSurface`, so a `SurfaceView` shows it, with the
  first frame shown before playback; audio clips play without a view. Controls are
  play, pause, seek, rate, loop and mute; state, time, duration and video size are
  readable, `position()` is a `Live<f32>`, and `set_waker` reports state changes.
  `rndr::media::Recorder` records the default input to WAV, Ogg Opus or FLAC on
  Linux (GStreamer) and to AAC (`.m4a`) or WAV on macOS (`AVAudioRecorder`, with
  microphone permission checks and requests), with pause, resume, cancel,
  elapsed time and a `Live<f32>` input level for meters.
  Linux builds need the GStreamer development packages. See
  [crates/rndr_media/README.md](crates/rndr_media/README.md).
- **Desktop settings, links and cursors:** the runner publishes the desktop's
  `SystemAppearance` (light/dark, accent colour, reduced motion) and sends
  `SystemAppearanceChanged` when it changes; `UiTheme::follow_system` applies the
  light/dark preference. The OS reduced-motion setting makes the motion runtime
  snap layout and transform animations. `request_open_url` opens checked `http`,
  `https` and `mailto` links in the default handler (`xdg-open`, `open`,
  `ShellExecuteW`, or a new browser tab). `CursorStyle` covers the CSS cursor set,
  including `Hidden` and resize cursors, besides custom RGBA images. Linux is tested
  natively; macOS and Windows are compile-checked only.
  `cargo run -p rndr_render --example os_basics` shows them.
- **Window chrome:** `WindowConfig::titlebar: Some(Titlebar::new(40.0))` lets the
  app draw its own titlebar. On macOS the content runs under a transparent title
  bar and the traffic lights stay, centred in the band (or placed with
  `Titlebar::traffic_lights`); `WindowChrome::leading` says how much room they take.
  On Windows and Linux the native frame goes, `rndr_ui::window_controls` draws
  minimize, maximize and close, and a resizable window gets 6 pt resize edges with
  matching cursors. A `WindowDrag` element moves the window when pressed; buttons
  and fields inside it keep their presses, a double-click maximizes (or follows the
  macOS setting) and a right-click opens the window menu on Windows.
  `WindowConfig::backdrop` asks for Mica, Acrylic or Tabbed on Windows 11 and
  vibrancy on macOS when the window is `transparent`. The macOS material is an
  `NSVisualEffectView` behind the content view, so the Metal layer can show
  through. Linux and the browser ignore `Backdrop`. Linux X11 is tested natively
  for the transparent window; macOS and Windows are compile-checked only.
  `cargo run -p titlebar` shows the titlebar. `cargo run -p investigation` is a
  three-pane console on that material.
- **Launches, links and the app icon:** `rndr_render::single_instance(id)` in `main`
  keeps one process per user: a later launch hands its arguments to the first and
  returns `false` (a socket in `$XDG_RUNTIME_DIR` on Linux, a named pipe on Windows;
  macOS already keeps one process). The primary window's world gets `UrlOpened` for
  each `myapp://…` link the OS opens with the app (launch arguments on Linux and
  Windows, the get-URL Apple event on macOS), and `Reopened` for a launch without a
  link or a macOS Dock click, after the runner shows and focuses that window. Links
  pass through unchecked. `set_app_icon(png_or_jpeg)` sets the runtime icon;
  `Session::app_id` matches windows to the shell's app identity. See
  [desktop app icons](docs/desktop-apps.md#desktop-app-icons-development-and-release)
  for development runs and macOS, Windows and Linux release packaging.
- **Text features and selectable labels:** `TextStyle` and `TextSpan` take OpenType
  `FontFeature`s (`FontFeature::on(b"tnum")`) and variable-font `FontAxis` values
  (`FontAxis::new(b"wght", 550.0)`), applied by the Parley shaper; a span's settings
  follow the style's. `TextSpan::strike` draws a strikethrough. A `Selectable` label
  with `SelectablePlugin` selects by drag, double-click (word) and triple-click
  (paragraph), extends with Shift, copies with Ctrl/Cmd+C, selects all with
  Ctrl/Cmd+A, publishes the primary selection and shows an I-beam. Selection is
  paint-only: it does not re-lay out or reshape text. Native clipboard behavior is
  covered by headless tests only.
- **Rich composer:** structured documents add `underline`, `strike`, `code` and
  mention `pill` marks. `toggle_mark` flips one mark across a selection while keeping
  each run's other marks; Ctrl/Cmd+B, I and U call it. `insert_pill` inserts an atomic
  pill: carets step over it, Backspace and Delete remove it whole, and typing next to it
  never extends it. `selection_html`, `to_html` and `paste_html` exchange a safe HTML
  subset (marks, links, pills, headings, lists, quotes) with plain text as the fallback;
  scripts, styles and unsafe link schemes are dropped. Copy writes `Clipboard::html`
  beside the text and paste prefers it. The native runner exchanges it with the OS
  clipboard; that path is covered by headless tests only.
  `cargo run -p rndr --example text_features_gallery -- out.png` renders a gallery.
- **Document editing:** source sessions and structured editing have explicit ownership
  and regression coverage. The structured editor remains experimental; native IME,
  clipboard and assistive-technology acceptance must be checked independently of
  headless tests. The [editing epic](docs/design/native-document-editing-epic.md)
  records the staged design, not a blanket claim that all proposed APIs shipped.
- **Desktop platforms:** macOS, Windows, X11 and Wayland have different capabilities.
  Wayland may ignore positioning, visibility, focus and window-level requests;
  global shortcuts depend on the portal grant, and Linux tray icons need a host.
  A successful build does not certify every native interaction.
- **Observation:** the Unix transport captures a live whole-window surface and a
  matching flattened accessibility tree, subject to explicit content policy and
  fail-closed privacy checks. It is not component-targeted capture, proof of OS
  compositor presentation, or native screen-reader/IME certification.
- **Pen input:** the pen probe is a hardware-validation spike, not a supported,
  cross-platform tablet API.
- **Publishing:** 0.9.1 publishes `rndr_core`, `rndr-flow`, `rndr_paint`, `rndr_std`, `rndr_term`, `rndr_ui`, `rndr_app`, `rndr_liquid`, `rndr_chart`, `rndr_liquid_ui`, `rndr_canvas`, `rndr_canvas_ui`, `rndr_render`, `rndr_media`, `rndr_graph`, `rndr_view`, `rndr_markdown`, `rndr_markdown_ui`, `rndr_browser`, and `rndr`. The facade's optional `chart`, `liquid`, `canvas`, `media` and `browser` features version-depend on those crates, so they are packaged before the facade. `rndr-flow` is a separate optional dependency with no facade feature. Examples stay unpublished. This tree does not upload. See [package policy](docs/ui-status.md#package-policy).

## Documentation

| Topic | Guide |
| --- | --- |
| Semantic components, themes and composition | [UI README](crates/rndr_ui/README.md) |
| Declarative screens, effects and headless testing | [Kit README](crates/rndr_kit/README.md) |
| Offline app starter and local macOS packaging | [Desktop apps](docs/desktop-apps.md) · [Recovery evidence](docs/desktop-recovery.md) · [Native release gates](docs/desktop-readiness.md) |
| Data tables and inspectors | [Data components](docs/data-components.md) · [Data editors](docs/data-editors.md) |
| Selection and popup ownership | [Selection controls](docs/selection-controls.md) |
| Virtualization and stable row identity | [Virtual lists](docs/virtual-list.md) |
| Source-backed mutation and undo | [Source editing contract](docs/source-backed-editing.md) |
| Structured document architecture | [Editing epic](docs/design/native-document-editing-epic.md) · [Structured editor](docs/design/native-document-editing-e5.md) |
| Live Markdown content and controls | [Host-filled slots](docs/markdown-host-slots.md) |
| Unsaved state and native close/quit | [Safe close](docs/safe-close.md) |
| Capture, privacy and evidence limits | [Native observation](docs/native-observation.md) · [Component capture](docs/component-capture.md) · [Frame sequences](docs/frame-sequence.md) |
| File drag position | [File drop](docs/file-drop.md) |
| Hands-on appearance checks | [UI polish](docs/ui-polish.md) |
| API reference for published versions | [docs.rs/rndr](https://docs.rs/rndr) (may differ from this checkout) |

## Development

Start with a focused headless test, then run the gates appropriate to your change:

```sh
cargo test -p rndr_core
cargo fmt --all --check
git diff --check
```

A headless frame test creates an `App`, supplies a `Viewport` and `Input`, calls
`rndr_paint::frame`, then asserts on state or paint. See the
[copyable interaction/snapshot test](crates/rndr_paint/tests/pattern.rs).
Time-dependent core tests can use `Sim` and a manual clock instead of sleeping.
Do not update snapshots merely to hide an unexplained regression.

[CONTRIBUTING.md](CONTRIBUTING.md) covers naming, mutation ownership, module
boundaries and verification commands. The [CI workflow](.github/workflows/ci.yml)
is the source of truth for the broader platform/feature matrix. The
[maintainability record](docs/design/codebase-maintainability-plan.md) explains
recent refactoring decisions and their evidence.

## Inspiration and acknowledgements

Bevy inspired rndr's entity/component/system approach and plugin-oriented composition.
rndr is an independent implementation with its own ECS, layout, UI, document
models and desktop lifecycle; it does not depend on Bevy.

The desktop stack builds on projects including winit, wgpu, Parley, Swash and
AccessKit. Bundled font licensing is recorded alongside the assets.

## License

MIT. See [LICENSE](LICENSE).
