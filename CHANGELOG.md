# Changelog

## Unreleased

- `rndr_demo` (not published): six short films made in code, with their music, in a cinema that also saves pictures and videos of them. `cargo run --release -p rndr_demo` opens it.
- `Frame::into_scene` gives a painted frame as a canvas, to show one app inside another, such as on a screen in a 3D scene.
- All `ScenePainter`s of a renderer draw with the same pipelines. Before, each made its own, so a scene with many live canvases took long to start and held as many copies of them.
- `rndr_kit`: an `Image` on the first screen of a `Shell` window shows. Its decoding was handed to an executor that the window replaced before anything ran, so it never happened.
- An image that `load_image` decoded before a window showed is kept. Before, it was dropped with the events of that update, so a picture on the first screen of an application was often missing.
- `SourceSession::reload` changes only what lies between the first and the last difference. Selections, folds and scrolling elsewhere stay where they are, and a view at the top stays there. Before, all of the text counted as replaced, so a `CodeEditor` whose value grew scrolled to its end. **Behavior change:** the `ChangeEvent` of a reload covers that part and not the whole document.
- A window shows on Windows. It is made hidden and shown with its first frame, but that frame waited for a paint message, which Win32 need not send to a hidden window, so it could stay hidden for good. The runner now draws the first frame itself once the device is ready. An application that shows its window in a `NativeHost` to get around this no longer needs to.
- `NextPaint` hands the next painted frame to a callback once, before Render systems run, so an application can draw its own window again at another size for a screenshot.
- Accessibility relations (controls, labelled by, described by, active descendant) name only nodes in the same published tree. One that pointed at a hidden, unmarked or folded entity named a node the platform never received.

- `filter::Wipe` draws. Paint adds a mask pass to the node's group after its `Filters` and `Dissolve` while `amount` is above 0, draws nothing of the node at 1, and fades the node's glass as a dissolve does. Linear, blinds, barn, iris, clock and checker patterns are measured in points from the node's layout rect, so they stay crisp at any scale and move with the node's `Transform`, with an antialiased edge `softness` points wide. `filter::wipe_wire` encodes it as filter mode 9.
- `HeldKeys` tells which keys are down, for what goes on while a key is held. Insert it as a resource; `App::update` keeps it. The key queue is unchanged.
- `rndr_kit`: `Canvas` is a box the app paints and hears the pointer on. `Button` takes `icon`, and `IconButton` a `variant` and a `tooltip` of its own. `Slider` takes `on_release` and `show_label`. A `Column`, `Row` or `Scroll` that is `instant` swaps what is in it without fading. `Shell` takes `setup`, and draws when the pointer moves, so hover and tooltips show without a click.
- A canvas inside a scroller draws only what is in view of it. Before, it went on over what is beside the scroller, as nothing but its own box clipped it.
- Icons in a label are all one em wide. A face with a glyph of its own for an icon's scalar, such as Inter, made some of them wider, with a gap after them.
- `rndr_motion` (unpublished): upgrades the 3D viewport to Cook-Torrance GGX PBR with sky-baked multi-scattering IBL, clearcoat, 4-cascade stabilized shadows, horizon-based GTAO, Karis bloom, AgX tone mapping with IGN dithering, and 8 `ViewMode` inspection buffers. **Visual change for existing scenes:** the PBR, IBL, and AgX lighting pipeline slightly shifts tones and contrast on existing scenes (for example, sunset plain ground shifts slightly darker/cooler compared to the prior Blinn-Phong + ACES path).
- `rndr_motion` (unpublished): adds CAD shell, sweep, loft, chamfer, fillet, and linear/circular array `Step`s (`design` feature); up to 32 dynamic `LocalLight`s (`Point`, `Spot`, `Area`), screen-space reflections (`Scene3d::ssr_strength`), exponential height `Fog` with CSM light shafts, procedural/sculptable `Terrain` with wind-animated `Foliage`, and multi-channel 3D PBR painting (`PaintCanvas3d`, `PaintBrush`, `paint_pick_hit`) with document persistence (`Edit::SetLights`, `Edit::SetFog`, `Edit::SetTerrain`, `Edit::SetSsr`).
- `rndr_motion` (unpublished): adds cinematic `PostProcess` (Bokeh DoF, camera motion blur with `Scene3d::camera_cut`, chromatic aberration, vignette, film grain, and Lift/Gamma/Gain grading persisted via `Edit::SetPost`), `AnimStateMachine` / `BlendSpace1D` / `BlendSpace2D` / `SpringChain`, Catmull-Clark `SculptMesh` with 8 brushes and `.glb` export, deterministic `ParticleSystem`, arc-length `Sequencer`, procedural `MaterialGraph` & persisted `MaterialPreset` (`Edit::SetMaterial`), seam-preserving QEM `simplify_mesh` / `LodChain` / `Frustum`, `NavMesh` / `CrowdSim`, and 3D `SpatialMixer` with HRTF panning, Doppler, and room reverb.
- `rndr_motion_ui` & `rndr_game` (unpublished): adds persisted Studio viewport controls for `ViewMode`, SSR, Fog, Terrain, Grade, Material presets, and Lighting rigs; adds the Rapier-backed `GameWorld` unified simulation runtime (`PhysicsEngine`, terrain heightfield collisions, fixed-timestep physics, spring chains, navmesh crowd steering, particles, sequencer, and spatial audio) with `rndr_game::prelude::*` re-exports and the `showcase` example.
- `rndr_character` (unpublished): new crate that makes people for games. A `Person` is a short list of how someone is built (over 60 sliders from CC0 MakeHuman data), their hair, clothes and materials, and becomes a rigged `.glb` with twelve moves that keeps the list, so it can be changed later. A `Character` is the same as an editable mesh with lasting point and face ids, shape keys, a rig with automatic and painted weights, PBR materials and motions, read from and written to any skinned `.glb`.
- `rndr_motion` (unpublished): `Edit::SwapModel` gives a character another model and keeps its keys, animations and what hangs from its bones. `Play::wear` changes the clothes of someone while a game goes on. `Document::model` and `Document::bones` tell what a character is made of.
- `rndr_character` (unpublished): `Style::Real` makes a person to be seen from near, next to `Style::Simple`, which stays as it was: strands for hair, brows, lashes and beards, painted skin and eyes, and clothes with seams, stitches and folds. `Complexion` has freckles, blush, eyeliner and lipstick, and `Person::fringe` and `Person::locks` hair over the forehead and beside the face. New clothes are a hooded jacket, a turtleneck, headphones and a headband. A picture on trousers, leggings, shoes or a skirt covers all of them; before, only a small corner of it was seen. The `portrait` example draws someone like that in a city.
- `rndr_motion` (unpublished): a material of a model can be skin, hair, an eye or cloth, which the lighting of each knows about. Light goes through skin, and shines along strands. A `.glb` says so in `extras.rndr_stuff`. Bokeh is smooth where it is large. **Visual change:** bumps of models that come without tangents were lit upside down, and are not any more.
- `rndr_character` (unpublished): people are alive in their moves. They blink and look around when they stand, keep their eyes ahead when the head turns, and show in their faces that they punch, get hurt or win. Tails, long hair and locks swing on seven new bones (`HairBack1` to `HairBack3`, `LeftHair1`, `LeftHair2`, `RightHair1`, `RightHair2`). `Idle` is six seconds long instead of three. A `Style::Real` face has closed lips, eyes with a light in them, fuller brows and lashes, and more life in its skin.
- `rndr_motion` (unpublished): Play shows what animations do with a face. Before, only bones moved there, and a face stayed as the timeline had it. Depth of field leaves out blurs of a dot or two, so all of a face is sharp and not only its eyes.
- `rndr_motion` (unpublished) includes [RNDR Fold](docs/rndr-fold.md) for viewport geometry, lighting, actor buffers, joint placement and grid navigation. `Scene3d::pick_many` shares work across a group of viewport samples and returns a hit or miss for each in order.
- `rndr_motion` (unpublished): lamps, spots and panels cast shadows, up to six lamps at once. A map is only drawn again when something in it changed. **Visual change:** a `LocalLight` went through everything before. `LocalLight::without_shadows` has it like that again. `LocalLight` has a new field, `shadows`.
- `rndr_motion` (unpublished): people talk. `Play::talk` has them say `Line`s to each other while the game waits and the camera shows whoever speaks, and `Play::chat` while it goes on. Mouths follow a recording, or the letters without one, faces show a `Feeling`, and heads and eyes turn to who speaks. `PlayEvent` has a new value, `Talked`. `rndr_motion_ui` shows the words, and plays the recordings. The `talk` example of `rndr_game` has two conversations.
- `rndr_motion` (unpublished): in Play, a thing between the camera and a hero fades when it hides enough of them, about a fifth. Before, it already did when it was in front of the air beside an ankle. Things that hide enough of someone together all fade. `Play::hides` tells what is in front of whom, which parts it hides, and whether it fades for that.
- `rndr_motion_ui` & `rndr_game` (unpublished): a game says what shows over its picture with `Player::hud`: cards for heroes, bars for bosses, moves with their keys and how long they wait, combos, clocks, counts, meters, goals, a radar, marks with arrows to them, damage that flies off, and any view of `rndr_kit`. `Player::look` has all of it, with questions, talks, the pause and the end, look like `HudLook::arcade`, `clean` or `legend`, or one of your own. **Visual change:** a game without either has a new HUD too. `PlayerAct` has a new value, `Press`.
- `rndr_motion_ui` & `rndr_game` (unpublished): more for a HUD: a `MiniMap` made from the level, a `Compass`, `Crosshair` with a scope, signs for hits and for where they come from, `Ammo`, `News`, `Bag`, `Rank`, `Dial`, `Board`, `Chat` and `Letter`. `Hud::title` and `Hud::cinema` tell a story, `HudLook::visor` and `cozy` are two more looks, and `Hud::look` changes the look during a game. Parts that a game takes out leave the way they came. The example `five_games` shows all of it.
- `rndr_motion` (unpublished): `Play::plan` is the level from above, `Play::aimed_at` the enemy in the middle of the picture, and `Play::add_news` keeps what happened for a list. **Fixed:** the camera of a `PerspectivePreset` stayed where it was while the hero walked, until the player looked around. A step of a game with many objects takes about half as long: 5.5 ms rather than 10.7 with 2000 blocks.
- A frame in which painting a canvas needed more room for letters drew letters and rounded boxes from the wrong part of the atlas, for that one frame. It is laid out and painted again now. `App::refresh_text` does the first half of that, for who paints by themselves.
- `rndr_motion_ui` & `rndr_game` (unpublished): a HUD can be a file, `NAME.hud.json`. **HUD** in the studio makes one without code: parts are dragged to their places over the game, go into line with each other, and have their settings, looks, fonts and colours beside them. **Try it** plays the game with it. [HUDS.md](crates/rndr_motion_ui/HUDS.md) says how to write one by hand. `--check` tells all that is wrong with it, and `--picture` draws it. `Player::hud_file` shows it in a game and follows changes, `Player::design` and `Hud::design` take a `HudDesign`, and a scene can have one of its own, with `Edit::SetHud`. `HudPart::scaled`, `HudPart::behind`, `Hud::put_at`, `HudText` and `HudPicture` are for HUDs in code too. `Play::numbers` has all numbers that a game remembers.
- Text of a canvas that is drawn at another size than that of the window, as most text of a zoomed canvas or a HUD is, made all text on screen be laid out again, several times in each frame. It doesn't any more. A frame of the HUD screen of the studio takes 74 ms rather than 863 in a build without optimization.
- A label that can be cut short, such as that of a button, could show parts of other letters when much text came and went, as its letters were not kept for it.
- `rndr_game` (unpublished): `Level::dark` takes the sun away, and `Level::light` hangs up a lamp. The `corridor` example has a few.
- `rndr_motion_ui` (unpublished): **Make a person** in the library and **Change this character** open a screen for body, face, hair and clothes, and by hand for bones, weight painting and materials with their pictures. **Realistic** and **Simple** are beside each other, and someone new is realistic. **Save a file…** writes a `.glb`.

## 0.9.1

Compatible with 0.9.0. The twenty published crates use version 0.9.1 and still require Rust 1.95. Everything since 0.9.0 is additive, plus a bound relaxation on single-threaded wasm. Native `GpuEffect` still requires `Send` and does not require `Sync`. The upload order is unchanged. This tree does not upload.

### Browser

- A missing graphics adapter on wasm is `GpuError::NoAdapter`, available from `take_gpu_startup_error` after device init finishes. It does not panic, and the window stays up with no device. Native startup still panics. `GpuError::Device` is an adapter that rejected the device or the surface configuration; on wasm that also does not panic.
- Feature `webgl` (off by default, on `rndr` and `rndr_render`) compiles wgpu's WebGL2 backend. On wasm, instance creation tries WebGPU first and WebGL2 second, and only then returns `NoAdapter`. The feature pulls `wgpu-core` into the wasm binary. On `wasm32` without atomics, `GpuEffect` and `ShaderEffect::new`'s filler require `MaybeSend` instead of `Send`. `MaybeSend` is empty there, so an effect can hold WebGL resources. `GpuEffects` stays `Send + Sync`. Native targets, and `wasm32` with atomics, still require `Send` and do not require `Sync`. `EffectContext` stores the adapter in a new private field next to the private target views it already had, and reports device limits through `supports_compute`, `supports_storage_textures`, `float_color_target`, and `can_render`. WebGL2 has no compute shaders or storage textures, may lack `Rgba16Float` render targets (glass blur then draws without the blur pass), may run without MSAA, and drops stencil path clips when that format is not a render attachment. `Stage::project` and `PostChain::apply` return the existing `ExportError::Format` when `Rgba16Float` cannot be rendered. Headless `Exporter` has no canvas, so it cannot fall back to WebGL2.

## 0.9.0

This release adds calendars, conversations and a launcher-style command palette. The twenty published crates use version 0.9.0 and require Rust 1.95. `rndr_graph`, `rndr_view`, `rndr_markdown`, and `rndr_markdown_ui` join the crates.io release set.

When upgrading from 0.8, update struct literals for `PaletteCommand`, `PaletteProps` and `PaletteHandle`. The command and props constructors supply the new defaults. Consumers that inspect `PaintFrame` should read solid borders from `quads` as `QuadKind::Ring`.

### Browser and canvas

- On macOS the embedded browser reports new-window requests and page focus, supports page find and zoom, presents a Safari user agent, and supports host images and frosted overlays over the page.
- Canvas paths take gradients. `Canvas::fill_gradient` and `Canvas::stroke_gradient` shade a path with a `PathGradient`, linear or radial, placed in the path's own units, with any number of `GradientStop`s. Each pair of stops is drawn as a band, as quad gradients are, in linear light, and with premultiplied alpha, so a stop fading to transparent keeps its hue. `FillStyle` and `StrokeStyle` gain a `gradient` field; a struct literal needs `gradient: None`, and `FillStyle` is no longer `Copy`. Every path vertex now carries its band, so path vertex data is three times its former size.
- `text_revision` advances whenever the text engine is replaced or its fonts, fallbacks or atlas change. Labels already lay themselves out again; a size an application measured itself and kept can be kept with the revision and measured again once that differs, instead of holding a measurement from an engine installed later, such as the fallback a test harness replaces.
- `rndr_paint::labels` places labels beside what they name: each on the first clear side of the eight compass sides, nearest a chosen way first, inside a frame, off boxes such as glass over the view, off other labels and off every dot but its own. Lines are avoided wherever some side crosses none. Labels that must show go first and step further out when crowded; the rest are left out where there's no room.
- `motion::animate_value` animates a number of the application's own, named by any hashable key rather than an entity, for what a painter draws itself: a highlight, a fade. It uses the same curves and clock as entity motion, jumps under reduced motion, and counts as running motion, so the runtime keeps frames coming while it moves. `value_of` reads it from anything that can read the world; `set_value` and `forget_value` jump and drop it.
- `Frame::texts` lists the text canvas painters drew in a frame, each run with the box its glyphs cover in window points after every transform and layer, and the opacity its layers give it. Text in a fully transparent layer is left out. A test can check where labels actually landed instead of the painter recording what it meant to draw.
- `rndr_paint::items` makes what a canvas painter draws choosable: the host lists `Item`s, each a disc or box in the slot's view points under a key of its own, and `hit` finds the one under the pointer (lower `rank` in front, then the nearest edge within its `reach`), `navigate` says what a key does among the named ones (arrows by direction, Home and End, Enter and Space to choose once, Escape to leave), `publish` puts the named ones on the slot as list items for assistive technology with the focused one marked, and `key_of` turns an assistive Click back into the key. An item keeps its access id while it stays listed; one that leaves loses it, so a Click queued for it is refused.
- `FeedbackHandle::set_tint` shows a progress bar's fill or a ring's arc in a colour of its own instead of the theme's accent, for a value whose colour means something, such as a reading in its category's colour. A tinted bar's track takes a faint wash of the same colour instead of the neutral grey. `None` goes back to the accent and the neutral track; it survives remounting by key.
- `Canvas::triangles` draws triangles shaded from a colour at each corner. Colours blend across a face in linear light and premultiplied, as path gradients do, and faces that share corners shade smoothly across their edges, so a projected solid can be lit rather than flat. It records the new `Op::Triangles`, drawn through the path pipeline.
- `ShaderEffect` is a `GpuEffect` made from a fragment shader and named, typed `Inputs`: numbers, `vec2`s, `vec4`s, colours converted for the target, and lists of `vec4`s. It builds the pipeline for each target, the uniform buffers and the quad over the slot, writes the shader's `Inputs` struct from the same description so the layout can't drift, and hands the shader the slot's rect, data, target size, scale and time as `site`. Each frame a closure sets `Values` by name; a wrong name or type panics rather than shifting what the shader reads.
- `rndr_view` projects a typed view tree onto `rndr_ui` widgets. The catalog document is `crates/rndr_view/catalog/v0.json` (`rndr-view/v0`). The crate does not depend on Grapheme. See [crates/rndr_view/README.md](crates/rndr_view/README.md).

### Frame sequences

- Feature `capture` (off by default, and not part of `observe`) records an application to a deterministic image sequence. `sequence::FrameSequence` steps a `ManualClock` by the nearest nanosecond to `index / fps`, runs update, layout, and paint, and reads the frame back through the existing headless exporter. `CaptureApp` installs that clock, a headless executor, the viewport size and scale, the default appearance, and the bundled text engine when `parley` is on. See [docs/frame-sequence.md](docs/frame-sequence.md).
- Long frames can split into substeps (default 1/120 s, at most 240 per frame) so scroll flings and stepped physics integrate on a bounded delta. Only the last substep is painted. `with_max_substep(Duration::ZERO)` is one update per frame.
- `FrameSink`, `PngSequence`, and `FfmpegPipe`. The pipe spawns `ffmpeg` from `PATH` and writes raw RGBA; a missing binary is an error, and ffmpeg is not a build dependency. The exporter reuses its readback texture and buffer across frames of the same size.
- `Input::set_pointer` and `Input::push_scroll` script a click, drag, or wheel beside `Input::push_key`. The `frame_sequence` example records a text field, a caret, a card transition, and a scrolling list at 3840×2160.
- Browser, media, and terminal views still follow wall time. `SystemAppearance.reduced_motion` keeps the caret shown; that flag and `MotionSettings.reduced_motion` jump offsets.
- `Exporter::device`, `Exporter::queue`, and `Exporter::render_frame_texture` (feature `capture`) hand a frame to the GPU as a sampleable texture, reused for the same size and format. `FrameFormat::Srgb8` stays the default. `FrameFormat::Linear16` is linear `Rgba16Float`; `read_frame_texture` encodes it back to 8-bit sRGB and `read_linear` returns the premultiplied linear channels. `FrameSequence::render_textures` delivers that texture to a `GpuFrameSink`. The UI target has no depth buffer. See [docs/frame-sequence.md](docs/frame-sequence.md).
- `stage` (feature `capture`) draws those frames as textured quads. `Camera` is a perspective or orthographic view-projection. Each `ProjectedQuad` has its own model matrix. The pass has its own depth buffer, builds a mip chain, and writes premultiplied `Rgba16Float` that `Stage::read` encodes to 8-bit sRGB. `Stage::SUPERSAMPLE` is the capture scale for a 2× UI texture. The quad pass is multisampled at `Stage::DEFAULT_SAMPLES` (4) when `Rgba16Float` can resolve it, otherwise at 1, the same rule as a frame target. `with_samples` requests another count and `samples` reports the one used. Resolve averages premultiplied samples into the reused single-sample target. `max_channel_delta` compares readbacks; `DEFAULT_CHANNEL_TOLERANCE` (8) is the usual limit. See [docs/stage.md](docs/stage.md). The `projected_frame` example writes one tilted frame.
- The same pass now writes a sampleable linear depth. The hardware depth stays multisampled and is not sampled; a second `Rgba16Float` target stores `(distance, coverage, 0, 0)` and resolves with the colour. `post::PostChain` then runs an optional depth of field (Vogel gather, 256 taps), bloom (soft knee, half-resolution dual filter), subpixel mask (off by default), and an Uncharted 2 tonemap with vignette and grain. Grain is hashed from the frame index and a seed. Intermediates stay premultiplied `Rgba16Float` and are reused while the size and pyramid do not change. `FrameSequence::render_projected` is UI, project, post, then the sink. `ExportError::Mismatch` is a frame whose size does not match the pass. The `lens_sequence` example racks focus across 48 frames. See [docs/stage.md](docs/stage.md).
- `projected::ProjectedSurface` (feature `capture`) is a component on an entity in the existing world. The entity's subtree is the offscreen UI. The component holds the stage size, the capture scale, the camera and lens, the quad model, and an optional `PostConfig`. `FrameSequence::render_surface` paints that subtree, projects it, and runs the post chain once per frame. Edits to those fields in `on_frame` apply to that frame. The stage and the chain stay allocated while the size is unchanged, and they are dropped when the component is removed or the entity is despawned. `render_projected` is unchanged, and a build without `capture` does not include the node. The `surface_sequence` example tilts a card and racks focus. See [docs/stage.md](docs/stage.md).

### Graphs

- `rndr_graph` is a new crate for node-link graphs. `ForceLayout` runs headlessly: nodes repel within a grid, links pull toward a rest length weighted by mass, a faint pull stops drift, and it cools to sleep. Positions and pins carry over by id when the graph changes, and while a node is pinned the layout stays warm and links go slack as far as their `while_dragging` share says. `Graph` holds the host's nodes (label, `Shape`, radius, mass, colors, optional seed; `seed_near` places one beside another) and edges (rest length, pull, color, width, dash, `Bend`). `scene` has the edge curve, shape outlines, hit testing and bounds, and `paint_graph` records it all into a canvas, with a glow ring per node, labels that keep their screen size, and everything outside a `Focus` faded back.
- `GraphView` puts a graph on a `pan_zoom` surface: it steps the layout about 60 times a second from the frame clock, pins a dragged node under the pointer, pans on a drag through empty space, fades in the hovered or selected node's neighborhood, reports double-pressed nodes through `take_activated`, and glides to fit the graph once it first settles (`fit`, `reveal`). The `graph-map` example shows a context map and exports it with `--export`.
- `GraphView` is usable from the keyboard and by assistive technology. Its slot becomes a focusable group (named by `access_name`) whose nodes are list items with their connection count and on-screen bounds. The selected node is the focused one: arrow keys move to the nearest node in that direction, Home and End to the first and last, Enter or Space activates, and Escape clears. An assistive Click activates too, and a focus ring marks the node while the keyboard indicator shows (`GraphTheme::focus_ring`, defaulting to the theme's selection color).

### Borders

- A solid `Border` is drawn by the quad shader, like fills and gradient borders, instead of as a stroked path, so its curves are as smooth as the fill's. On a rounded shape with an opaque border, the fill now stops under the border and no longer shows as a rough fringe outside it. Code that inspects a `PaintFrame` finds solid borders in `quads` (`QuadKind::Ring`), not `draws`.

### Calendars

- `MonthPicker` chooses a day from a compact month. `MonthView` shows a month of `CalendarItem`s with bars across the days they span, as many rows as fit, and a count of the rest. `HourGrid` shows one to seven days hour by hour, with overlapping events side by side and a line at the current time. With `HourProps::editable`, dragging makes, moves and resizes events and reports `CalendarDragged`. All report `CalendarPicked` and are fully usable from the keyboard. Each handle's `pick_at` says what is under a point, for context menus. `CalendarDate` is a plain date, so no date library is needed.

### Conversations

- `Conversation` shows messages between people as bubbles that fit their text. Messages sent close together form a run with one time under it, and each day gets a heading. It stays at the newest message until the reader scrolls up, then offers a button back. Each `ConversationMessage` has an `extras` column for the host's own content, and `message_at` says which one is under a point, for context menus.

### Pan and zoom surfaces

- `rndr_paint::pan_zoom` is a surface you pan and zoom, pulled out of the canvas editor's view so other painted views (a graph, a map) behave the same. A host keeps a `pan_zoom::Camera` and a `PanZoom` for its `SurfaceSlot`: `PanZoom::take_wheel` at the front of the Input schedule claims the wheel before layout's scroll pass, and `PanZoom::update` applies trackpad pinch and two-finger pan, the wheel (pan, or zoom about the pointer with the primary key) and any `glide_to`, returning the camera, the slot-relative pointer and whether the person moved it. A press on the surface holds the pointer until release; controls laid above the slot keep their presses and wheel (`pan_zoom::covered`). `keep_awake` keeps frames coming while a glide or the host's own animation runs. `glide_at` lands exactly on its ends.
- The canvas editor's `CanvasView` runs on it; its panning, zooming, glides and capture are unchanged.

### Command palette

- Palette commands can carry a `subtitle`, a `badge` with a `BadgeTone`, an `image` (a texture id drawn round in place of the icon) and a `verb`, shown as "↵ Verb" on the active row in place of the shortcut. Subtitles show when `PaletteProps::subtitle_row_height` is set, which mounts the list with variable heights so those rows grow to two lines. The row description now joins subtitle, badge and shortcut.
- `PaletteProps::placement` can be `PalettePlacement::Centered`: a launcher across the window near the top, over a dialog's dimmed backdrop.
- `PaletteHandle` has three host containers: `header` between the field and the results (shown while it has a visible child), `detail` beside the list (`PaletteProps::detail_width`), and `body`, which `set_body(PaletteBody::Custom)` shows in place of the results while the field keeps focus and typing. The combobox then controls the body.
- `PaletteHandle::set_keys` installs a host key hook that sees the field's keys first, Escape and Tab included; declined keys go on to the palette and popup as before.
- `PaletteCommand::indent` sets a row in from the edge, so results can nest.
- Add `collections::ActivateOnClick` to `PaletteHandle::list` to run a command with a single click. Double-click remains the default.
- A new query starts from its first match, scrolled to the top. The row that was active before typing used to stay active while it still matched, so Enter could run something other than the best match. `PaletteHandle::activate_first` does the same for hosts that show other results for the same text.
- `PaletteCommand`, `PaletteProps` and `PaletteHandle` have new public fields. Code that builds them with struct literals needs the new fields; `PaletteCommand::new` and `PaletteProps::new` fill them.

### Accessibility

- Painted composites can expose more than links. An `AccessOverlay` node now activates when it is an enabled link with a target, or an enabled, focusable button, list item, tree item or option (`access_overlay_node_activatable`); the native bridge advertises Click for those and a URL only for links. Unfocusable list items, such as markdown bullets, stay passive.
- An overlay node published as `focused` becomes its owner's active descendant while the owner has keyboard focus: the platform focus moves to that item and the owner reports itself unfocused. The flag is ignored while the owner is not focused.

### Terminals

- The PTY reader parses output as it arrives and coalesces redraw requests. Rows that move during scrolling reuse their shaped glyphs and decorations.
- Hosts can restore history in an offline terminal with `TerminalReplay` and present the completed grid in one step. `fit_terminal_to_layout` updates cell geometry before paint when a pane changes size.

### Fixes

- Frames cost far less in windows with many controls: tooltips share one hit test per update instead of two each, and component lookups no longer use SipHash.
- A Secondary button on glass or a translucent panel no longer paints an opaque content tile into the material: its face becomes a light wash of text ink (stronger on hover and press) with a one-point stroke. Opaque hosts and high contrast are unchanged.
- `OwnsDrag` marks an entity whose presses are its own gesture: a scroll port around it no longer captures a drag that starts inside it, as it already did not for splitters and editors.
- `HorizontalWheel` lets a vertical wheel gesture move a scroll port horizontally. `collections::NoScrollIndicator` hides its indicator while keeping wheel input active.
- A focused command palette field keeps its theme fill instead of washing out to grey in dark appearances.
- Command palette icons no longer clip. A Lucide glyph is set at text size on a text line, taller than the fixed 16-point box it had, so the shaped glyph was cut at its bottom and right edges; it now takes its own size, centered in a well as tall as the line.
- A variable-height list whose rows fit its viewport no longer reports content a milli-point taller than the viewport, which painted a scroll track on lists that cannot scroll. The slack that holds a scrolled anchor still applies once the list is scrolled.
- Quiet controls rest clear on glass and where no ancestor paints a surface, instead of as canvas-colored tiles. On glass the material now shows through a resting quiet button, and controls in a band that floats over other panes (a title band) show what is behind them. Hover, press, selection and high contrast are unchanged. A hostless control's focus gap is clear too, so the window behind it separates ring from face.
- `OverlayFrost` is an app-wide backdrop blur for every popover that did not choose its own (`OverlayChrome::blur` is `None`): menus, palettes, selects, tooltips and toasts. It shows where the app's `Token::Overlay` fill is translucent, and high contrast and `Transparency::Reduced` ignore it.
- `rndr_term::TerminalPalette` themes terminals: as a world resource it sets the default text, background and cursor and the sixteen ANSI colors that indexed colors 0–15 and named colors resolve to. Programs that set colors with OSC 4, 10, 11 or 12 still win until they reset them, and color queries report the palette. The terminal's default background and fill follow it.
- Quiet controls and the focus-ring gap rest clear on a translucent host too. The host already paints its wash, so painting it again on the control read as a darker capsule. Opaque hosts are unchanged.

## 0.8.0

Workspace 0.8.0. The same sixteen crates publish in the same order as 0.7.0. This release breaks some public APIs; see [Breaking changes](#breaking-changes). Minimum Rust version remains **1.95**. 0.8.0 is a 0.y release, not a 1.0 stability promise.

### Scene light

- `light::Elevation(points)` gives a node a height above the surface below. It casts a soft key shadow away from the scene light (the `LightEnvironment` resource), longer, softer and fainter the higher it sits, plus a tight contact shadow under its edge that fades as it lifts. Moving the light moves every shadow. Glass with an `Elevation` uses it as its height, so its own cast shadow agrees and no box shadow is doubled. Authored `Shadows` still draw, under these; without an `Elevation` nothing changes. See [docs/design/scene-lighting.md](docs/design/scene-lighting.md).
- `motion::Prop::Elevation` animates height, so a lifted or dragged card's shadow grows continuously. `Material::elevation` sets glass height directly.
- `light::Emissive { color, intensity, radius }` and `fx::Glow` light nearby glass: each frame the strongest 8 become point lights (`light::Emitters`), and glass takes on their colour as a faint wash plus a brighter band along the rim facing each light. Positions come from layout; a light inside a transformed parent uses its untransformed place.
- `scene_light` example: cards at four heights, a glass card and a glowing orb that tints it, under one light; hover lifts a card, click moves the light.
- Fix: glass inside a blurred, faded, filtered or moved group refracted an empty offscreen layer and came out near black. It is now drawn just before the group, in the scene behind it, fading and moving with the group (translation and uniform scale). It is not blurred or filtered with the group and sits beneath the group's other content; under a rotated group it stays in the layer as before.
- `ui::SurfaceLighting` on `UiTheme::lighting` chooses how menus, popovers, dialogs, hover cards and toasts cast shadows. `Authored` (the default) keeps the fixed shadows. `Scene` gives them a height instead (`Elevation::height`: overlays 12 pt, dialogs 24 pt), so they cast key and contact shadows away from the scene light like any other lit node. High contrast keeps the authored shadows, and switching back removes only the heights the theme added. The `overlay_components` example takes `--lit`, and `--dialog` to capture a modal dialog.

### Transitions

- `motion::Prop::Radius` animates an entity's uniform corner radius: a card rounding into a pill, a square into a circle. It jumps under reduced motion.
- `Transition::blur(sigma)` and `.blurred(sigma)` fade through a blur; `Transition::dissolve()` breaks content up in a fine noise pattern with a soft lit rim, without fading. Blur and dissolve join a transition only when set, so a plain fade leaves an app's own `Blur` alone. Under reduced motion a dissolve becomes a short fade.
- `motion::replace(outgoing, incoming, transition)` swaps one element for another in place: the old one lifts out of layout as an absolute overlay where it was drawn and exits while the new one enters in its slot. With `Transition::blur` it is a blur-replace crossfade.
- `filter::Dissolve(amount)` is the component a dissolve animates; it runs after a node's `Filters`, and a dissolving node's glass fades with it.
- `transitions` example with a `--capture` strip.

### Physics

- `physics::Draggable` lets you pick an entity up, throw it and land it on a snap point. It follows the pointer from its layout position on one or both axes once the pointer moves 4 points (`DRAG_SLOP`), stretches past its `bounds` with the scroll rubber-band curve (or stops hard with `rigid`), and on release projects where its speed would carry it and springs to the nearest snap point starting at the release velocity. `lift` raises it while held, so it casts a longer shadow. `handle` limits drags to one part, such as a sheet's grabber. A press catches a throw where it is drawn. See [docs/design/physics.md](docs/design/physics.md).
- `physics::snap_to`, `snap_index` and `is_dragging`; events `DragStarted`, `DragReleased` (velocity, target, snap) and `DragSettled`. A focusable draggable steps between snap points with the arrow keys, Home and End, and publishes its snap point as a `NumericAccess` value that assistive technology can read and set. Under reduced motion it lands at once.
- `physics::project` (where a throw coasts to, on the continuous decay scroll flings follow) and `physics::rubber_band` (moved from scroll, which now uses it; behaviour unchanged). Scroll ports no longer capture a press on a draggable.
- `physics::Body` keeps an entity moving after a throw or `physics::impulse`, slowing along the exact decay scroll flings use, so an unbounded coast ends where `project` says. With bounds it meets walls on each axis: `Walls::Bounce(restitution)`, `Walls::Stop`, or `Walls::Spring` (runs past and springs back, like an overscrolled list). A `Draggable` with no snap points and a `Body` coasts on release instead of landing; a press catches it. `body_velocity`, `is_coasting` and `stop`; events `BodyHit` (axis and speed, for sound or haptics) and `BodySettled`. Frames keep coming while anything coasts. Under reduced motion a body doesn't coast.
- `physics::Collider` makes an entity solid to other colliders under the same parent: circles (`Shape::Auto` picks one for a round square) or rectangles. Overlaps are pushed apart and momentum is exchanged along the contact by `mass` (area by default) and `restitution`. A collider without a `Body` is a fixed obstacle; a body being dragged shoves others without being pushed back. Contacts run in sub-steps of at most 4 ms, so a run of frames is reproducible under a fixed clock. `BodyContact` reports each hit with its closing speed.
- `physics_bodies` example: a cue puck, a rack of six and a fixed post in a tray; throw the cue to break. `--capture` writes a strip of the break.
- `physics_sheet` example: a bottom sheet with three detents and a grabber, a drawer, and a deck of cards you can toss; `--capture` writes a strip of a scripted drag, flick and toss.

### Physics in components

- `split::SplitSashProps::detents` (and `panes::WorkspaceProps::detents`): a released divider comes to rest on the nearest of these ratios to where its speed would carry it, gliding there on a spring, so a flick skips a detent. Keys and assistive sets are unchanged, and take over from a glide. A host that persists each ratio and remounts a frame or two late does not rewind the glide.
- Tab strips make room while a tab is dragged: the slot it left closes and a gap opens where it would land, on a spring. When the host applies the move, tabs glide from where they were drawn; a close or insert glides too. Under reduced motion they jump. The drag ghost has a height, so it casts a shadow.
- `sheet::Sheet`: a bottom sheet or left or right drawer that rests on detents given as visible sizes. A bottom sheet has a grabber; drawers drag from anywhere. Content goes in a scroll port that shares drags with the sheet. Arrow keys step between detents (up opens a bottom sheet; left opens a right drawer). `SheetHandle::open_to` and `detent`.
- `physics::Draggable::scroll_handoff`: share drags with a scroll port inside. Pulling content back toward its start scrolls it first, then moves the draggable, even mid-gesture; pushing moves the draggable until it reaches its bounds, then a new drag scrolls the content. A drag handle also admits presses in shared content. Scroll ports ask the draggable before they move, so the outcome doesn't depend on system order.
- `workspace_panes` example: dividers rest on thirds and the middle, and a terminal sheet peeks from the bottom; `--flick` writes a strip.

### Canvas editor

- `rndr_canvas_ui::chrome`: controls that float over the canvas, whiteboard style. A glass dock of tool icons along the bottom (the active tool marked), history and zoom bottom-left (with the zoom level, which resets to 100% on click, and zoom to fit), and a compact style panel top-right: colour and fill swatches, stroke and text sizes, and duplicate, delete, group, ungroup and arrange for a selection. The panel shows the selected object's style. A secondary click on the canvas selects what is under it and opens a context menu. Mount it over the container that holds the canvas slot; the canvas takes presses everywhere the controls aren't. The fixed `panels` remain.
- `CanvasView::grid` draws a dot grid that stays evenly spaced as the camera zooms; `CanvasView::glide_to` moves the camera over a quarter second (zoom eased on a log scale), stopped by any user pan, zoom or press, and immediate under reduced motion. The zoom buttons and fit glide.
- Trackpad and touch gestures over the canvas: pinch zooms about the pointer, two-finger pan moves the camera.
- `OverlayTheme` gains `grid`.
- The `canvas-editor` example uses the floating chrome; `--panels` shows the fixed toolbar and side panel.
- Connected arrows. An arrow drawn from one shape to another attaches its ends to them (`rndr_canvas::Binding` on `Line::start_binding` and `end_binding`, aimed at the shape's centre), and stops just outside each shape's outline, rectangles and ellipses, rotation included. Moving, resizing, rotating or deleting a shape re-routes or releases its arrows in the same transaction, so one undo restores both; dragging an end attaches it to what it lands on or lets go, and dragging an arrow away on its own lets go. Live previews follow too. `rndr_canvas::bindings` has `binding_at`, `route` and `follow` for hosts.
- Curved lines: `Line::bend` bows a line to the left of its direction; a round handle at its middle drags the bend and snaps straight near the chord. Painting, hit testing, arrowheads and the selection outline follow the curve. The sample arrow in `canvas-editor` is attached and curved.
- More shapes: `ShapeKind::Triangle`, `Diamond`, `Star` and `Hexagon`, drawn with tools of the same names (keys G, D, S, X) behind one "More shapes" button in the dock that shows the shape in use. Their outlines (`rndr_canvas::geometry::shape_polygon`) are used for painting, shadows, hit testing (hollow ones only on the outline), arrow attachment and SVG export in `create-view`; they are written to scenes only when used.
- `Tool::Highlighter` (Y) draws wide, translucent ink with `BrushKind::Highlighter`. `Tool::Laser` (K) leaves a red trail that narrows and fades over 0.6 s (`LASER_FADE_MS`) and never becomes part of the document or its history; `OverlayTheme::laser` colours it. `CanvasEditor::animating` says a trail is still fading, and `CanvasView` keeps frames coming while it fades or the camera glides (the glide used to wait for the next input on an idle window).
- `rndr_core::has_runtime` tells whether a world can arm timers, for code that runs both in an app and in a bare `World`.
- Copy, cut and paste on the canvas: Ctrl/Cmd+C, X and V (unless a text field has focus) and in the context menu. Copied nodes, with their children and the arrows among them, go through the app's `Clipboard` as tagged JSON text, so they paste into another canvas document or app window. A paste lands where the copy came from, each further paste of the same copy 16 units down and right, or in the middle of the view when that place is off screen; one undo removes it. An arrow keeps an attachment only to a node pasted with it. Plain text pastes as a text node, or into the text being typed. `rndr_canvas::clipboard` (`copy`, `parse`, `paste`, `bounds`) is the headless part; `CanvasEditor::copy`, `cut` and `paste`, and `view::clipboard(world, ClipboardEdit)` for hosts. Images keep their `asset_id`, so pasting one into a document without that asset shows it as missing; system clipboard images are not pasted yet.
- Large boards. The canvas view paints only nodes whose painted bounds (stroke and shadow included) reach the visible part of the slot, through `paint::paint_nodes(.., visible)`; `paint_scene` still paints everything, for export. `SceneIndex::children` looks children up instead of scanning every node. The view, overlay and style panel read `CanvasEditor::shown_nodes` (borrowed unless a draft, preview or text edit is showing) instead of copying the scene every frame. Gesture drafts use `rndr_canvas::preview_operations`, which applies operations without validating the whole scene; saving still validates. Scene size checks count JSON bytes without building the text. In release, with 10,000 nodes and a 1280x800 view, a frame's scene paint went from 12.7 ms (33,000 draw commands) to 0.8 ms (264), a drag frame from 13 ms to 3 ms, and saving a move from about 50 ms to 16 ms; `cargo run --release -p rndr_canvas_ui --example canvas_cost` measures it.
- Fix: undo history on large boards. Every step stored the whole paint order, twice, so the 4 MB history cap kept as few as 16 steps on a 10,000-node board. A step now stores order only in proportion to what changed (nothing for an edit in place, positions for added nodes, the whole order only for a reorder), and large boards keep the full 100 steps. Records written by older versions still load and undo; records written now are not readable by older versions once they hold such a step.
- Minimap: `CanvasView::minimap` shows an overview of the board in the bottom-right corner: frames and shapes (at any depth) as a two-tone silhouette, the view as an outlined rectangle, and other people's pointers as dots. Pressing or dragging on it moves the view there. The chrome turns it on and adds a switch beside the zoom controls. Its content is an occupancy grid merged into runs, so drawing it costs the same for any number of nodes, and the view reuses it until the document changes (0.01 ms a frame at 10,000 nodes; 1.6 ms after an edit). `rndr_canvas_ui::minimap` has the placement, projection and painting for hosts; `OverlayTheme::minimap` colours it. `CanvasEditor::generation` changes whenever the saved document shown changes, for caching work like this.
- Presence, for live collaboration over any transport: `CanvasEditor::presence()` is what to share (the pointer over the board, in scene coordinates, and the selection), and `set_peers` shows other people (`Peer`: name, colour, pointer, selection) as cursors with name labels, the same size at any zoom, and their selections outlined in their colour. The host sends and receives presence however it likes, as with remote saving. `overlay::paint_peers` draws them; the view calls it. The `canvas-editor` export shows two sample peers.
- Pages. `Scene::pages` lists a board's pages and a root node names its page with `Node::page` (left out: the first page); a scene without pages is a board of one page, so existing scenes read unchanged. `Operation::SetPages` adds, renames, reorders and removes pages, removing what is on a removed page in the same undo step. See the format in [crates/rndr_canvas/README.md](crates/rndr_canvas/README.md#pages); `rndr_canvas::pages` has `nodes_on`, `on_page` and `page_of`. The editor works on one page at a time (hit testing, selection, select all, arrange, paste, the minimap and drawing all stay on it) with `pages`, `page`, `set_page` (each page keeps its camera), `add_page`, `rename_page`, `delete_page` and `move_page`. The chrome has a page menu top-left: the pages, a new page, renaming the shown page in a field below the button (Enter keeps the name, Escape leaves it), moving it up or down, and deleting it. `CanvasEditor::rename_shown_page` names the page shown, turning a board without pages into one named page. `Presence` and `Peer` carry a page, and peers on another page are not drawn. `paint_scene` and `visual_bounds` paint and measure the first page; paint another with `paint_nodes` and `pages::nodes_on`.

### Live tuning

- `ui::tune`: read named values where they are used, every frame, with `tune::number(world, name, default, range)` and `tune::toggle(world, name, default)`; the first read registers each one. `tune::set`, `tune::reset` and `tune::values` (`name = value` lines). `tune::TunePanel` lists every registered value as a slider with its value or a named switch, adding rows as values appear, with Copy values (to the clipboard, to paste back into code) and Reset. The `physics_forces` example tunes gravity, bounce, string length and motion blur live.

### Forces

- `physics::Gravity` gives a `Body` a constant acceleration, and `physics::Tether` springs it toward an `Anchor` (a fixed offset or another entity's drawn centre) at a rest length, optionally as a rope that only pulls when stretched. A body under force is stepped in sub-steps of at most 4 ms with exact per-step friction, wakes when it is free to move (gravity with nothing below, a stretched tether, a moved anchor), bounces off its walls, and settles exactly on a wall it rests against. Force-free bodies keep the exact coast. Under reduced motion forces wait. Bodies rest on walls and on each other: a body sleeps once slow and held up by a wall or a solid it is pressed into, so blocks stack and a stack stands still without using frames; taking a block from under others wakes the ones above.
- `physics_forces` example: a badge on a string from a draggable pin, and blocks that fall into a box and stack. A gravity and tether motion trace joins the checked-in traces.

### Motion blur and cropped flights

- `fx::MotionBlur` smears an entity along the way it is drawn moving, measured each frame whatever moves it (a spring, a drag, a coasting body, a contact), covering `amount` frames of travel at 60 Hz. It draws sharp below half a point and never smears under reduced motion. `fx::smear` reports the current smear. Rendered as a directional Gaussian pass on the entity's layer (`SceneLayer::smear`), spreading past its bounds like a blur. The `physics_bodies` pucks use it.
- `motion::CropAnchor` picks which point of the content stays put while a `fly` or `LayoutMotion` resize changes the presented size. `CropAnchor::CENTER` makes a thumbnail flying open reveal the middle of the full view, like an image cropped to fill, instead of its top-left corner; the flight's path is unchanged.

### Motion traces

- `rndr_core/tests/motion_traces.rs` records springs, a retargeted spring, a sequence, a flick onto a snap point, a coast with bounces, a contact and a stagger every 16 ms, and compares them with `tests/motion_traces/*.tsv` within 0.05. A change to how motion feels fails even when end states pass; regenerate with `RNDR_UPDATE_TRACES=1` after an intended change (see CONTRIBUTING).

### Sequencing and gestures

- `motion::sequence` runs a `Sequence` of phases in order. `then` starts a new phase once everything in the one before has settled; `with` adds a step to the current phase; `wait` holds for a time. Steps animate a property or colour, play a keyframe track, or enter or exit an entity. Because a phase waits for its springs to come to rest, the same property can be chained (rise, then settle back). `cancel_sequence` drops the phases still to come and `SequenceFinished` reports the end. Under reduced motion waits are skipped and each phase lands at once.
- `motion::VelocityTracker` estimates a dragged point's release velocity (a least-squares fit over the last 100 ms, zero after a 40 ms pause) to hand to `Anim::velocity`. Scroll flings now use it; their behaviour is unchanged.
- `motion_sequence` example: three cards lift in a wave under the scene light and a badge pops onto the last (click a card to replay), and a puck you can throw springs home at the speed you let go. `--capture` writes a five-frame strip; `--reduced` turns on reduced motion.

### Glass panes and tab strips

- `TabStripProps::translucent` clears the strip's bar and body so glass or a backdrop shows through; tabs are soft ink washes with rounded corners inside a rounded pane, and the active underline sits inside the wash. Opaque strips are unchanged.
- `WorkspaceProps::pane_appearance` gives every pane its own face, such as glass material, with rounded corners. A workspace over glass, a clear fill or a pane appearance uses translucent strips automatically.

### Effects

- `fx::Aurora` draws three rippling curtains of light with soft, irregular rays that fade as they rise, over a node's fill. `fx::Sparkles` draws twinkling four-point stars on a jittered grid over a node and its children, with a density per 100×100 points and a size. Both follow rounded corners and hold still under reduced motion.
- Fix: pure white (`0xFFFFFF`) in a built-in effect decoded as black, because the shader rounded the packed integer past what an `f32` holds. Glow, shimmer, mesh gradients and sparkles now keep white.

### Gradient borders

- `BorderGradient` paints an entity's border with a `Gradient` instead of one colour. The ring comes from its `BorderSides` (per-side widths and dash kept) or its `Border` width, follows `Corners`/`Radius` and corner smoothing, and the gradient spans the box, so linear gradients run edge to edge. Only the ring is painted; layout and hit testing are unchanged.
- `BorderGradient::spinning(period)` turns the gradient once every `period` seconds, a rotating highlight; it keeps frames coming only while shown and holds still under reduced motion.
- `Gradient::Conic` sweeps clockwise around a centre from a start angle, for fills and borders. `Gradient::sweep(colors)` builds a seamless loop, `Gradient::horizontal` a left-to-right pair, and `Gradient::stops`/`stops_mut` read stops of any kind.
- Rings and fills draw analytically on the quad pipeline, one band per stop pair, with no offscreen passes. The `decor_gallery` example gains a row of gradient borders.

### Code syntax highlighting

- Fenced code in markdown views, the markdown editor and liquid code blocks is
  tinted by its info string. `CodeLanguage::from_info` resolves Rust,
  JavaScript/TypeScript, Python, Go, C/C++, Java/Kotlin/C#/Swift/Scala/Dart,
  JSON, TOML/INI, YAML, shell, CSS, HTML/XML, SQL and diff, including common
  aliases (`rs`, `ts`, `py`, `sh`, ...). Unknown or missing languages keep the
  previous output.
- Rust block comments nest, as in the language: `/* a /* b */ c */` is one comment. Other languages still close at the first `*/`.
- `code_tokens` and `code_spans` classify keywords, types, functions, strings,
  numbers/constants, comments, meta (attributes, macros, decorators, keys) and
  diff insertions/deletions as ordered, disjoint, char-aligned ranges.
- `MarkdownTheme` gains `type_name`, `function`, `meta` and `deleted` ink and
  `code_palette()`; the UI theme maps token classes to the hue tokens, and every
  class keeps 4.5:1 contrast on `CodeFill` in all four palettes.

### Pane workspace

- `panes::PaneTree` is a host-owned model of tiled, tabbed panes with pure edits: `split`, `move_tab`, `reorder`, `select`, `close_tab` and `set_ratio`. An emptied pane collapses into its sibling. See [docs/panes.md](docs/panes.md).
- `panes::Workspace` draws a tree as nested `SplitSash`es with a `TabStrip` per pane and turns drags, reorders, selections and resizes into `WorkspaceEvent::Changed` with the edit applied; close arrives as `CloseRequested`. Each tab has a stable view entity that moves with it, so live content survives moves, splits, rebuilds and maximize. A drop cue shows where a dragged tab will land. `focus_neighbor` and `toggle_maximize` support keyboard pane navigation; `hide_single_tab` gives terminal-style tiles.
- Tab strips: tab icons and close buttons draw inside their slots instead of being clipped to a sliver, titles are centred with them, and a closable tab is sized for its close button so short titles no longer truncate.
- `workspace_panes` example.

### Filters

- `Filters` on a node runs an ordered list of image filters over the node and its children; `BackdropFilters` runs them over whatever is drawn behind it, inside its corners, after any backdrop blur. Each filter is its own pass, so a later filter sees the earlier ones' result (duotone then halftone gives coloured dots; the reverse tints a dot screen). Up to eight per node.
- `Filter::Duotone`, `Halftone` (cell, screen angle, optional paper), `Dither` (8×8 Bayer, 2–16 levels), `Pixelate`, `Scanlines` (CRT, optional roll and flicker), `ChromaticAberration`, `Desaturate` and `Tint`. Filters run on sRGB values, so dot sizes, dither levels and luminance follow perceived brightness. Sizes are logical points and patterns are anchored to the node's top-left, so they stay put when it moves and crisp at any scale. Rounded corners and parent clips are kept; under reduced motion flicker holds still. Layout, hit testing and accessibility are unchanged.
- `filter_gallery` example, and a README capture.

### Image zoom and pan

- `ImageZoom` is a zoomable, pannable viewport over one texture. It fits the whole image at zoom 1; drag pans, Ctrl/⌘ + wheel and pinch zoom about the pointer, the wheel pans once zoomed (and passes through to scrolling ancestors at fit), double-click toggles fit and a closer look, and with focus `+`/`-`/`0`/`1`/arrows zoom, fit, show actual pixels and pan. It reports `ZoomChanged { source, view, committed }`; mounting a different `ZoomPan` adopts it. The image draws as one `ImageView` cropped to the visible part, so it needs no clip and keeps its corner radius. `ZoomPan` exposes the fit, clamp, zoom-about-point, pan and placement math. `image_zoom` example with `--capture`.
- `ImageZoom` fit never enlarges past actual pixels: an image smaller than the viewer shows sharp at its own size, centred, so zoom 1 and actual pixels agree for it.

### Components

- `ColorPicker` is a colour panel: a saturation/value square and a hue strip you can drag, click or step with the arrow keys (Shift for bigger steps), a preview, a hex field (`#RGB` or `#RRGGBB`, applied live and on Enter, reverted when invalid) and optional swatches. It keeps the user's draft and reports `ColorChanged { source, color, committed }`; mounting a different value adopts it. `ColorWell` is a swatch-and-hex button that opens a picker in a glass popover and reports as itself. `Hsv`, `color_hex` and `parse_color_hex` convert colours. Colours are opaque sRGB.
- `fx::ColorField` (core) draws the saturation/value square for a hue, or a hue strip, exactly per pixel in sRGB, so the colour under the pointer is the colour a picker reports. A gradient would blend in linear light.
- `Avatar` shows a person or agent as initials on a tint derived from the name, with an optional photo (a texture id; the initials show until it decodes) and a presence dot (`AvatarStatus`). `AvatarGroup` overlaps up to `max` faces with a hairline edge and a "+N" chip, and reads as "Ana, Ben and 3 others". Both are one image to assistive technology.
- `ShortcutRecorder` shows a shortcut as `Keybind` chips. Activating it records the next chord with a modifier, or a function key, and reports a `Keystroke` in `ShortcutRecorded`; Escape cancels, Backspace clears, and Tab or moving focus stops it. The host owns the value.
- `RecordsKeys` (core): while the focused entity carries it, the keymap and action chords stand down and its `KeyNavigation` hook sees every key first, modified chords included. OS-level global hotkeys and native menu accelerators still fire.
- `TextArea` is a multi-line field: Enter inserts a newline, and it grows from `min_lines` to `max_lines`, then scrolls. It is core's `Prompt` on a `TextField`, so editing, undo, clipboard and IME behave as in other fields.
- `Composer` drafts grow to six lines: Shift+Enter adds a line, Enter still sends, and the send button stays on the last line.
- `people_and_forms` example with `--capture`.

### Motion

- `motion::Stagger` offsets one motion across a group so it reads as a single gesture. Neighbours start `step` seconds apart, counted from the start, the end, the centre or an index (`StaggerFrom`), and `max_total` caps the spread so long lists compress their steps. `stagger_enter`, `stagger_exit` and `stagger_animate` apply it; a delayed entrance holds its hidden values until its turn. Under reduced motion the group moves together.
- `RollingNumber` shows a formatted value (`"1,284"`, `"$12.40"`, `"98%"`) whose digits roll to each new value, rightmost first; other characters stay put. Digits use tabular figures. A wider value rolls each place from the figure it showed, so 999 → 1,000 rolls. Nothing rolls on first mount, reduced motion snaps, and the text is the accessible name.
- `motion_choreo` example: a cascading activity list and a rolling total, with `--capture` writing a strip of frames mid-motion.

### Fixes

- `PointerPassThrough` lets hit testing pass through a clear container while still reaching its children; the toast stack uses it, so its margin and the gaps between toasts no longer swallow presses meant for the app.
- Modal dialogs dim what's behind them with the theme's scrim, drawn as a spread shadow under the dialog so it fades with it; menus and popovers don't.
- Drop targets are found where layout places them, not where a transient offset draws them, so a list that slides items aside under the pointer doesn't chase it.
- A moved, blurred or filtered node's shadow was clipped by its parent at the node's unmoved position, so a lifted card or sheet near an edge lost part of its shadow. The parent's clip now applies once, through the node's layer, after the move.
- A node's own outer shadows are no longer cut away by its own `ClipRounded`. Rounded menus, popovers, hover cards and toasts were drawing their shadows entirely inside themselves, so none showed; the clip still shapes the node's content and its children's shadows.
- Toast stacks leave 12 points of clear room around their toasts so each toast's shadow isn't cut off by the stack. The toasts sit where they did; the stack itself is 24 points wider and taller.
- Content inside a transformed node draws and hit-tests where the transform puts it. Layout clipped a transformed subtree against ancestors in untransformed space, and the renderer baked it into a viewport-sized target before transforming, so anything whose layout position was off screen vanished even when the transform moved it into view.
- Translucent paths blend their alpha once. Paths render into an offscreen target that holds premultiplied color, and its composite applied alpha a second time, so a path at 45% alpha looked like about 20%. Progress-ring tracks, canvas fills and other translucent vector paint now match a quad of the same color. Layer, blur and backdrop composites share the fix.

### Breaking changes

- `ui::UiTheme` gains a `lighting` field; struct literals need it (or `..UiTheme::default()`).
- `rndr_paint::SceneLayer` gains `smear`.
- `rndr_canvas_ui::overlay::OverlayTheme` gains `grid`, `laser` and `minimap`, and `editor::Overlay` gains `laser`.
- `rndr_canvas::ShapeKind` gains `Triangle`, `Diamond`, `Star` and `Hexagon`, and `rndr_canvas_ui::editor::Tool` gains those plus `Highlighter` and `Laser` (`Tool::ALL` now has 16); exhaustive matches need arms. `chrome::ChromeAction` gains `MoreShapes`, `Copy`, `Cut`, `Paste`, `Minimap`, `Pages`, `Page`, `AddPage`, `DeletePage`, `RenamePage`, `MovePageUp` and `MovePageDown`. Older readers reject scenes that use the new shapes.
- `rndr_canvas::Line` gains `start_binding`, `end_binding` and `bend` and is no longer `Copy`; build it with `Line::new` and struct update. `LineGeometry` gains `bend`, and `HandleKind` gains `Bend`. Scenes without bindings or bends serialise as before; ones that use them carry the new fields, which older readers reject.
- `rndr_canvas::Scene` gains `pages` and `Node` gains `page`; struct literals need them (or `..Scene::default()` and `Node::new`). `Operation` gains `SetPages`. Scenes that use pages are not readable by readers without them.
- `split::SplitSashProps` and `panes::WorkspaceProps` gain `detents`, and `physics::Draggable` gains `scroll_handoff`; struct literals need them (or build from `new()`).
- `motion::Transition` gains `blur` and `dissolve` fields; struct literals need them (or build from `Transition::fade()`).
- `motion::Prop` gains `Radius`, `Dissolve` and `Elevation`; exhaustive matches need arms for them.
- `Gradient` has a `Conic` variant, and `rndr_paint::QuadKind` has `Conic` and `RingBand`; exhaustive matches need arms for them.
- `rndr_paint::BackdropOp` is `Clone` but no longer `Copy`, and gains `filters`; `SceneLayer` gains `filters`. Struct literals need the new field (`SceneLayer` has `..Default::default()`).
- `MarkdownTheme` gains `type_name`, `function`, `meta` and `deleted` colours; struct literals need them.
- Closable tabs in a `TabStrip` are wider by one accessory slot, so their close button no longer crowds the title.

## 0.7.0

Workspace 0.7.0. The same sixteen crates publish in the same order as 0.6.0. This release breaks some public APIs; see [Breaking changes](#breaking-changes-1). Minimum Rust version remains **1.95**. 0.7.0 is a 0.y release, not a 1.0 stability promise.

### Glass components

- `Sidebar` is a glass navigation panel with a title, sections, a footer, leading icons and a selection pill. The host owns the selected row.
- `SegmentedControl` is a capsule of mutually exclusive options with a glass pill under the accepted value. It is a radio group to assistive technology, with a roving Tab stop and arrow keys that wrap.
- `Composer` is a capsule message field with a send button. Enter or the button emits `ComposerSubmitted` and clears the draft; a blank draft cannot be sent.
- `RadioGroup` and `Accordion` (`AccordionSection`, `AccordionToggled`) join the selection family. Selection stays host-owned through `SelectionChange`.
- `ProgressBar`, `ProgressRing`, `Spinner` and `Skeleton` show determinate and indeterminate progress; skeletons shimmer unless reduced motion is on.
- `Badge` (neutral, accent and tone variants), `Keybind` (platform modifier glyphs) and `vertical_separator`.
- `ComboBox`, `HoverCard` and `ToastStack`. A combobox's list follows its field, filters as you type and commits only on Enter or a click. A hover card opens on hover or focus without taking focus, and toasts stack without taking focus.
- Glass rows tint on hover and press with a capsule fill instead of an opaque control fill. `NavigationRow` no longer draws a selection edge bar in any contrast mode; selection is the row fill.
- `workspace_mock`, `sidebar`, `choices`, `feedback`, `display_pieces`, `overlay_components` and `fx_gallery` examples, each with `--capture PATH`.

### Glass rendering

- Node glass is a rounded slab with a key-lit rim and a cast shadow that grows with light loss and elevation (`OpticalMaterial::shadow_reach`).
- `OpticalMaterial::dome`, `dispersion` and `presence` shape the lens, split color at the rim and fade a surface in or out (`Prop::GlassPresence` animates it).
- `GlassGroup` smooth-unions up to eight neighbouring glass shapes so they merge like liquid.
- `CornerSmoothing` gives continuous (superellipse) corners to quads, clips and glass alike.
- Effects that sample the backdrop reuse their textures and copy only the region the glass reads, which removes a full-frame copy per glass surface.

### Effects

- Built-in `Glow` (optionally pulsing), `Shimmer`, `Grain` and `MeshGradient` components draw behind, in or over a node's fill. Animated effects hold still under reduced motion.

### Fixes

- Combobox: an enabled input method no longer blocks Tab and Escape; only a composition in progress does. Shift+Escape closes the list before an enclosing dialog. Inside a popup that does not cycle Tab, Tab dismisses that popup.
- The early key-navigation hook's result is reused only while focus is unchanged.
- A click-to-activate virtual list reports `Activated` only when the view accepted the click.

### Breaking changes

- `MaterialOp` is `Clone` but no longer `Copy`; it carries `merged: Arc<[RoundedGeometry]>` and `blend`.
- New public fields: `QuadShape::smoothing`, `RoundClip::smoothing`, `RoundedGeometry::smoothing`, and `OpticalMaterial::dome`, `dispersion` and `presence`. Struct literals need the new fields or `..Default::default()`.
- `AccessRole` adds `ProgressIndicator`, `RadioGroup` and `RadioButton`; exhaustive matches need arms for them.
- `QuietSelection` is deprecated and has no effect, since selected rows no longer draw an edge bar.

### Application palettes

- `UiTheme::palette` holds a `ColorPalette` with a standard-contrast color for every token in light and dark. The default is RNDR's existing palette, so nothing changes unless an application sets it. `ColorPalette::default().with(appearance, token, color)` replaces one token. Built-in controls, `core_theme`, and `markdown_theme` read it. High contrast ignores it.
- `Token::Tertiary`, `Token::Quiet`, and `Token::Faint` are text tiers below `Secondary`, and `Token::Link` is hyperlink text. In RNDR's palette, `Tertiary` is at least 4.5:1 and `Faint` at least 3:1 on the canvas, navigation, content, and raised surfaces. `Link` defaults to the `Accent` color, and the markdown theme's link color now comes from `Link`. In high contrast, the tiers use the text color and `Link` uses the accent color.

### Markdown visual fixes

- List bullets and task checkboxes start on the paragraph text edge instead of hanging 12 points into the margin, however wide numbered items make the shared marker column. Numbers still align on their period, and item text keeps its column.
- Bold, inline code, math, and `{{font}}` / `{{size}}` spans take their ink from the theme text token. The previous palette was a light-on-dark default, so those runs were faint on a light surface. Named color spans still use the color written in the note.
- Inline `$...$` math is italic serif in the markdown editor and in the core markdown view. There is no math layout engine, so the expression is not typeset. The editor hides the dollars until the caret is inside the span. The core view now turns math parsing on; it previously left the dollars in the text.
- Task checkboxes are a 14-point box with 4-point corners. An open box is a quiet well (`code_bg`) with a 1.5-point `muted` stroke; a checked box fills with the new `MarkdownTheme::accent` and draws a check glyph in `on_accent`, and the checked item's text takes the `muted` ink. List rows have no gap of their own: the item label's 12-point text inset is the only space after a marker, so a checkbox or bullet sits 12 points from its text instead of 20. Numbers drop their trailing inset for the same reason. Nested levels step by one marker column, so a nested marker starts on its parent's text edge. The font ballot glyph is not the checkbox.
- Tables draw a collapsed one-point grid in `MarkdownTheme::grid` (the strong stroke from `markdown_theme`). Header cells fill with `MarkdownTheme::header` (the raised surface). Cell text has the label inset above and below. Each row draws its own side, column, and bottom rules, and the header also draws the top one, so virtual rows never double a line, and cells stay clean on a host with a transparent page surface.
- A quote bar ends with its text instead of running through the gap below it, so it no longer butts into a following code block. It still runs through the gap into a block that continues the quote.
- The markdown scrollport keeps a lead above the first block and below the last. Heading line boxes and block slots include the text origin, and a table's outer height includes its padding and the caret text origin, so the title and the last table row are not clipped.
- GitHub and Obsidian callouts (`note`, `tip`, `important`, `warning`, `caution`, and the aliases already recognized) paint a tinted fill, a left accent bar, and a bold kind label from the theme tone tokens.
- Tabs size to their label between 72 and 240 points. A label that still does not fit ends in an ellipsis and reuses the truncation tooltip.
- Table column and row handles are a 6-point strip in a visible strong-stroke wash. They paint only while the pointer is over the table, focus is inside it, or the caret is in it. A focused cell keeps the same text insets as its neighbors (`RetainLabelBox`), so a value such as `241 ms` does not wrap only when the caret is in it.
- A Liquid fence with the caret in its body paints every field (tone, title, body, and the rest) as a labeled row inside the measured form height. A caret reproject keeps that height, so the kind line is not the only thing inside the clip. The host widget uses the fence tone: `tip` reads as Tip on the success tokens, not Info.
- The scrollport's content height is the measured block stack, so a block below the fold is not clamped back to the lead. Moving the caret into that block reveals it in the same frame that paints.

### Canvas

- `CanvasEditor::remote(mutation)` edits a document without a store. Saves show at once, as the confirmed document with unconfirmed edits applied on top, and wait in `take_outgoing()` for the host to send with any client or runtime. The host reports back with `confirm`, `fail`, `replace`, or `fail_get`. One request is in flight at a time, and each edit takes its expected revision from the last confirmed document as it leaves the queue. A storage failure keeps the request and its id until `retry`; a stale revision drops unconfirmed edits and asks for the document; undo and redo go through the store once nothing else is unconfirmed. `CanvasEditor::open` keeps saving through a `CanvasStore` in the same call.

- The canvas view leaves presses, hover and the wheel to anything a host paints above its slot, such as floating toolbars, unless a drag that began on the canvas is still held.
- `CanvasEditor::distribute(axis)` spaces three or more selected objects evenly, and `zoom_to_selection` fits the selection (or the scene with nothing selected). `OverlayTheme::from_theme` colors selection, guides and the eraser trail from an application palette.
- The icon set adds Lucide's `mouse-pointer-2`, `hand`, `pen-tool`, `eraser`, `shapes`, `frame`, `image-plus`, `group`, `ungroup`, `copy-plus`, `scan` and `move-up-right`. Icons stay sorted by id, so existing scalars move; use `Icon` rather than stored code points.

- `CanvasEditor::set_preview(Some(operations))` shows proposed edits over the document without saving them, for a proposal awaiting a decision; `None` clears it and `previewing()` reports it. Editing and hit testing keep using the saved document.

### Interaction polish

- Command palette rows rest on the popup's overlay instead of content-colored slabs: virtual list rows at rest, disabled, or not yet bound show the plane they sit on, and the palette's list is clear. Palette icons fill their 16-point slot, and a row's per-frame label pass no longer cuts an icon-only label to `…` or uses it as the truncation tip.
- Single-line labels on buttons, navigation rows, tab titles, virtual-list and tree rows, command palette items, and tooltips end in an ellipsis when they do not fit. A truncated label grows a tooltip with the full text unless the control already has one. The tooltip itself stays on one line; the truncation tooltip wraps so the full string can be read.
- Hover and press fills ease over 120 ms. `UiPlugin` installs `InteractionMotion`; `InteractionMotion::snap` or a zero duration settles on the same frame. A press is a different token from hover. `SystemAppearance::reduced_motion`, `MotionSettings::reduced_motion`, and a clock that has not moved also snap.
- `SplitSash` keeps its hit target and draws a centered line. Hover, drag, and keyboard focus each use their own token, and the pointer is the resize cursor.
- `RadiusRole` and `RadiusScale` name control, input, overlay (12), card, and chip radii. A rounded style clips its children to that radius. Focus rings use `Token::Focus` at `UiTheme::focus_width`.

### Frosted surfaces

- `Token::Glass`, `Token::Material`, and `Token::Panel` are translucent in light and dark standard contrast, and opaque in high contrast. `Surface::Transparent`, `Surface::Glass`, `Surface::Material`, and `Surface::Panel` mount those fills. `SplitSashProps::leading_fill` and `trailing_fill` follow a theme surface or stay clear, and the fill is resolved again when the theme changes. The default is still an opaque content pane.
- Quiet controls and the focus-ring gap follow a translucent host instead of painting an opaque canvas tile. Fully clear ancestors are skipped. `TreeProps::translucent` uses a light wash on dark themes and an ink wash on light themes, and the row recipe is that wash. High contrast keeps the solid tokens.
- Menus, the command palette, select popovers, tooltips, and toasts use `Corner::Overlay` (12). `OverlayChrome` optionally adds a `BackdropBlur` and a drop shadow: `open_menu_with`, `PaletteProps::chrome`, `SelectionProps::chrome`, `ToastProps::chrome`, and `TooltipHandle::chrome`. The default is still flat. The blur is of pixels the app has already drawn, not the desktop.
- The investigation console panes use those surfaces. The nested split's parent pane is clear, so the center and audit glass composite over the window backdrop instead of an opaque content fill. `--light` exports the light theme. Row times keep a reserved slot, the status chevron has a box inside the button, the last agent sits above the window corner, code tokens are glued so they do not break mid-token, and timeline details stay on one line.

### Diff presentation

- `DiffView` now uses compact code typography, full-row change fills, quiet hunk bands, and measured horizontal scrolling including unrealized long lines. First mounts fill the parent; existing host viewport sizing is preserved. Blank source lines are accepted.
- Additive `DiffAnnotation` / `mount_annotated` support old/new source-number cells and host-supplied UTF-8 syntax/inline-change spans without mixing coordinates into source text. Invalid annotation identities or ranges refuse before publication.
- Bundle OFL-licensed JetBrains Mono and register the generic monospace fallback, including in deterministic bundled-font rendering.
- Fix Parley `TextLayout::height` mixing device pixels with logical points at non-1× scale; explicit code line boxes now report their logical height consistently.

### Typography

- `UiTheme::ramp` is a `TypeRamp` of per-role `TypeMetrics` (size, line height, weight, tracking). The default is the previous ramp, so unchanged themes resolve identical styles. An application can supply its own metrics; roles and the independent UI/reading scales keep their meaning, and tracking scales with text.
- `Typography::Caption` (11/14) is compact metadata and `Typography::Overline` (11/14 semibold, tracked) is a group heading; the caller supplies letter case. Both use secondary ink through `text`.
- An inline icon scalar now reserves one em of advance with the Parley engine. It used to advance by the fallback face's notdef, about half an em, so its one-em sprite overlapped the next glyph. The sprite is also centred on the run font's cap height instead of hanging from the em top. Text without icon scalars still shapes in one pass.
- `Icon::GitBranch` (Lucide `git-branch`) joins the baked set. Icon scalars after it in sorted order moved by one; use `Icon` values, not literal scalars.

### Editor

- The focused insertion caret blinks (`CARET_BLINK`, 530 ms on/off) and `caret_visible` reports the phase. Moving the caret or changing the focused text shows it at once and restarts the interval. A selection, an unfocused view and `SystemAppearance::reduced_motion` keep it on, and those arm no timer. Paint skips only collapsed carets during the off phase.
- A selected `NavigationRow` shows a 3-point accent bar on its leading edge instead of prefixing the label with `| `. The label text is the caller's text; selection remains announced through the selected state.

- The editor's per-paragraph row cache now keys on the text style. A size, weight or tracking change (reading zoom, a new type ramp) used to reuse rows shaped at the old size: wrapped lines painted correctly, but the gutter numbers, scroll extent and window edges followed the stale wrap until the text changed.

### Investigation console

- `investigation` is a sample security console on the existing window material. The window is transparent and asks for [`Backdrop::Window`](crates/rndr_core/src/window_chrome.rs): Mica on Windows 11, and a behind-window vibrancy view on macOS. Linux and the browser still ignore `Backdrop`. The three panes are resizable `SplitSash`es. Investigations, closed cases, and agents are virtual lists; groups are a `VirtualTree`. `cargo run -p investigation`. `--export` writes a headless frame. `--features observe -- --observe` opens the native surface-copy session. Neither capture includes the window server's blur. See the example's crate docs for the visual gaps.
- macOS vibrancy is inserted behind the content view, as a sibling in the frame view. A subview of the content view composites above its Metal layer and would cover the app. The material, the transparent-window requirement, and the Windows Mica / Acrylic / Tabbed path are unchanged.
- A nested `SplitSash` estimates its span after the outer split has claimed its leading pane, and a fill estimate subtracts sibling bars. The first frame no longer sizes the inner leading pane against the whole window.
- `TreeProps::translucent` clears tree row fills. Hover and selection use a light overlay. Row labels use the control type size, disclosure marks are the icon chevrons, and a leaf draws no chevron slot.
- Text span highlights are inset and rounded. Selection quads stay full-height.
- At 1280×800 the groups list is tall enough for the visible rows, including Network, and the investigations list scrolls to make that room.

### Live markdown editing

- A Liquid fence in the markdown editor is the `rndr_liquid_ui` widget while the caret is outside its body, and structured fields while the caret is inside. Edits stay splices of the concrete tree. The tree now keeps YAML block-scalar continuation lines, `---` item separators, `| key: value |` rows, and pipe-table bodies, so those bytes are visible and addressable. Widget paint also shows emoji (when the fence has no icon), a timeline lane, granularity and layout, and a compact shortlist.
- The markdown editor parses link and image titles, GFM extended autolinks (`https://`, `www.`, email), inline math `$…$`, footnotes (`[^id]`, `^[text]`, and `[^id]:` definitions), and the Medousa spans Obsidian callouts, `==highlight==`, `[[wikilinks]]`, `![[image embeds]]`, `{{color|…}}`, `{{font:…}}`, `{{size:…}}`, and `::block::`. The concrete tree stays lossless. Markers stay hidden until the caret is inside the span, the same way bold and links behave. An image is an image block with a placeholder; the file is not fetched. A task checkbox toggles with one byte, `[ ]` or `[x]`. `- [Note]` stays visible text, and an ordered `1. [ ]` stays an ordered item.
- GFM tables in `rndr_markdown` keep the concrete tree as the source of the bytes. A header row and a delimiter row are a table only when they have the same cell count; `:---`, `:---:`, `---:`, and `---` are that column's alignment. An escaped pipe stays inside its cell, including `\\|` which still splits, and cells keep their inline syntax. Body rows may be shorter or longer than the header. The typed view is a table of those rows: alignment, each cell's source range, and its inlines. Insert and delete row, insert and delete column, set alignment, and edit a cell's text each compile to a small splice that keeps the row's padding, and the splice is journaled like any other edit.
- The markdown surface draws that table as a grid. The header uses the raised token and bold text. Cell borders use the strong stroke and cell padding uses the spacing tokens. Each column follows its delimiter: left, center, right, or none. Inline marks inside a cell, including links, code, emphasis, and the inline extensions, follow the same caret-in-span reveal as the rest of the note. Pipes stay hidden until the caret is on a pipe or in the delimiter row, which then shows that line's source. Tab and Shift-Tab move between cells. Tab in the last cell appends a row. Enter moves down and does not split the table. Arrow keys step through a cell and cross into the next one at the edge. A row or column handle, or a secondary press on a cell, opens a menu to insert or delete a row or column and to set alignment. Columns size to their text between 64 and 280 points and wrap the way other note text wraps. Typing, deletion, and those menu actions are the table commands above, so the journal stores the cell splice. Headless tests cover the bytes, journal replay, and the keys. A pixel check covers the header fill, the stroke, and alignment. No platform input method was run.
- `rndr_markdown_ui` (unpublished) mounts a retained typed editor on a `rndr_markdown::Session`. The concrete tree stays the authority. Typing, deletion, Enter, Backspace, mark toggles, headings, lists, quotes, code fences, and Liquid field edits compile to splices on that session, with one undo stack and copy/paste of the source bytes. `EditorSurface` is unchanged and is not given a markdown mode. `cargo run -p live-markdown`.
- The surface publishes an accessibility tree of the document: heading level, list, list item, paragraph, table, link, image, and a Liquid fence as a group named by its canonical kind (`FENCE_LANGS` in `rndr_liquid`, including aliases such as `procedure`). Offscreen blocks stay in the tree with empty bounds. `AccessCommand::SetValue` stays unsupported. A selection action against a stale revision is refused. Headless tests cover that tree. VoiceOver, NVDA, and Orca were not run.
- IME preedit is kept out of the bytes until commit, using the session composition API and core `text_frame`. That path is headless. A platform input method was not exercised.
- Incremental reparse no longer confirms a graft with a full parse on the release edit path. A window is published only when both edges are closed cuts: a list that still ends on a blank line is widened through the next non-blank line, and a list separated from the edit by only blank lines is included when the edit can change that continuation. Debug builds still compare the graft with a from-scratch parse. The edit fuzzer does the same check, at a few thousand steps on the CI seed plus a sweep of other seeds and raw block splices.
- Keystroke cost, measured by `cargo bench -p rndr_markdown_ui --bench keystroke` on this machine, release. Before this change a 1 MiB document (13,188 blocks) opened in 49.5 ms and a keystroke spliced and reparsed in 101 ms; at 5 MiB that keystroke was 717 ms. After, the same 1 MiB note opens in 45.8 ms and the keystroke splices and reparses in 853 µs (`widened=0`). A small note splices and reparses in 5.8 µs. At 5 MiB the keystroke is 8.6 ms: the byte buffer is still copied and later block offsets are still rewritten, so that cost is not flat. Reprojecting the 1 MiB block list is 8.0 ms; measuring the edited block is 16 µs. None of those figures are a claim about a native shaper.

### Virtual tree

- `rndr_ui::tree::VirtualTree` is a virtualized tree for file trees and outlines. The host owns the nodes. The tree lays out and paints only the visible window, and it asks the host to load children of an expanded branch that does not have them yet. Rows draw indent guides, an optional icon, a label, secondary text, and a badge. Selection is single or multiple: click, Shift range, and Ctrl or Command. The keyboard follows the tree pattern (arrows, Home, End, Page, type-ahead, and `*` to expand siblings) with one tab stop. F2 asks the host to rename. A secondary press asks for a context menu on the next frame. Drag reuses item drag, with before, after, and inside targets; the host applies `reorder_nodes`. `reveal` scrolls a node into view, and keyboard focus stays in view. Rows publish tree and treeitem roles, level, expanded, set size, and position. Moves are announced on the polite live region. Headless only. See [virtual tree](docs/virtual-tree.md). `cargo run -p rndr_ui --example tree`.

### Tab strip

- `rndr_ui::tabs::TabStrip` is an editor and document tab strip. A tab has a label, an optional icon, a dirty mark, an optional pin, and a close button. Middle-click, Delete, and Ctrl+W (Cmd+W on macOS) ask the host to close when the tab allows it. The tablist uses roving focus: Left/Right/Home/End move, Enter and Space activate. Overflow scrolls horizontally, with chevrons and a menu of the tabs that are not fully in view. The selected tab is scrolled into view when it changes and when the strip first has a size. Drag uses the item-drag primitive. Before/after zones reorder inside a strip or move a tab onto another strip. A pane-edge drop emits a split request (direction and tab id) the host can mount as a `SplitSash`. Alt+Left and Alt+Right move a tab the same way. The strip does not apply order or splits; the host does, as with `Reordered`. Moves are announced on the polite live region. See [tab strip](docs/tab-strip.md). `cargo run -p rndr_ui --example tab_strip`.

### Command palette

- `rndr_ui::palette::CommandPalette` is a focus-scoped combobox: a text field over `ListView::mount_virtual`, opened as an `AnchoredPopup` on the next `Layer`. Type-to-filter uses `fuzzy_match` unless the host installs a matcher. Arrow, Page, Home, and End move the active command. Enter activates it. Escape dismisses and returns focus to the anchor unless the host defers that key. Hosts can add prefix modes, sections, Lucide icons, and shortcut hints. Empty and loading are separate. Async results keep the current rows until `resolve` accepts the epoch of that edit. The field is a combobox, the list is a listbox, and the active option is the combobox active descendant. The `palette` example is a caller of this component. Headless tests only; VoiceOver, Narrator, and Orca were not run. See [command palette](docs/command-palette.md).

### Item drag

- In-app item drag, separate from file drop. A `DragSource` carries a host `DragPayload` (kind, value, and optional owner). A press stays a click until it crosses the scroll slop, then a preview follows the pointer and does not steal the hit. `DropTarget` accepts or rejects per payload. Hover reports before, after, inside, or an edge zone so a later tab strip can drop-to-split; this change does not build that strip or a kanban. Escape and a release outside an accepted target cancel. A drag near a scrollport edge autoscrolls, including virtual lists. Alt+Enter picks up a generic source; list and tree reorder use Alt+arrow. Announcements go to a polite live region. `ViewProps::reorder` is off by default. List and tree emit `Reordered` and leave the model to the host (`reorder_list`, `reorder_tree`). See [item drag](docs/item-drag.md). `cargo run -p rndr --example item_drag`.

### Split sash

- `rndr_ui::split::SplitSash` is a focusable splitter built on core `Splitter`. Pointer drag and clamping stay in `apply_split`. The sash adds a slider role, arrow keys with a configurable step, Home/End, double-click reset to a default ratio, an accessible name and value, and a `SplitSashChange` event the host can persist. Horizontal and vertical splits nest. A core handle on its own stays non-focusable. See [split sash](docs/split-sash.md).

## 0.6.0

Workspace 0.6.0. `scripts/publish-crates.sh` uploads sixteen crates in this order: `rndr_core`, `rndr-flow`, `rndr_paint`, `rndr_std`, `rndr_term`, `rndr_ui`, `rndr_app`, `rndr_liquid`, `rndr_chart`, `rndr_liquid_ui`, `rndr_canvas`, `rndr_canvas_ui`, `rndr_render`, `rndr_media`, `rndr_browser`, and `rndr`. First crates.io publish for `rndr-flow`. Examples, including Desktop Workshop, `source-session`, `titlebar`, and `lifecycle`, stay `publish = false`. Minimum Rust version remains **1.95**. 0.6.0 is a 0.y release, not a 1.0 stability promise. See [package policy](docs/ui-status.md#package-policy).

### New publishable crate

- `rndr-flow`: optional headless scope ownership for an application-owned world. Depend on package `rndr-flow` and import `rndr_flow`; there is no facade feature or automatic re-export. Covers F0–F5 foundations: lifecycle ownership and identity, bounded async work with cancellation and native completion gates, retained transitions, and coordinated close guards (including opt-in all-World Session validation). F6 and application migration are not included. Qualification is headless; native GUI/event-loop/platform behavior is not certified. Destruction is nontransactional. See [`rndr-flow`](crates/rndr_flow/README.md) and [session close validation](docs/design/rndr-flow-f5-session-close-validation.md).

### Liquid Markdown host

- Stream Liquid with `push_liquid_str` / `LiquidStream`: append reparses only past the last stable prefix, finished blocks stay mounted, and an unclosed fence shows a pending skeleton until it closes. `set_liquid_source` keeps unchanged block reader state on append or identical replacements.
- Persist Liquid component state across host-slot recycling and publish interaction envelopes for host-facing events.
- Recipe step timers (`Start` / `Pause` / `Resume` / `Reset`) survive recycling; deadlines use the app clock and emit `timer_*` envelopes (plus `LiquidEvent::StartTimer` on start).
- Feeds and dashboard tiles load through `LiquidHost::load_feed` without the renderer opening a network connection. Loads move through pending, ready, failed, and stale; a later failure keeps the last ready body. Tiles refresh manually or on an interval.
- Visual fidelity for Liquid blocks: styled prose fonts/size/alignment/line spacing, colored code tokens with a code accessibility role, chart tooltip overlays, and positioned slide image layers on a 640×360 stage.

### Markdown host slots and editing

- Markdown views virtualize blocks: only the visible window plus overscan is realized; heights are measured when realized and estimated otherwise. Host-slot roots stay stable across scroll-away. Opt-in recycling releases offscreen host slots when a view asks for it. **Migration:** `children_of(view)` is the realized window, not one child per block; keep document data on `MarkdownView::blocks()`. See [markdown host slots](docs/markdown-host-slots.md).
- Source commits and undo history store splices instead of cloning the whole document; views apply only the edited range.
- Plain-text editor scroll queries binary-search row tops; plain-text row heights are indexed instead of retaining every caret edge. Scroll anchors and whole-line folds survive edits. Idle frames skip reshaping labels whose stored layout is still current. Structured text hit-testing follows indented layout.

### Packaging

- Publish order and CI archive checks include `rndr-flow`. The facade package glob is narrowed so `rndr-flow` is not mistaken for `rndr`.

### Dependencies and known limitations

- **Known limitation (Linux `browser` feature):** unchanged from 0.5.0 — `glib` **0.18.5** remains via the pinned `gtk`/`webkit2gtk` stack (`RUSTSEC-2024-0429`). The optional facade `browser` feature stays off by default. Accepted for 0.6.0 with this disclosure.

## 0.5.0

Workspace 0.5.0. `scripts/publish-crates.sh` uploads fifteen crates in this order: `rndr_core`, `rndr_paint`, `rndr_std`, `rndr_term`, `rndr_ui`, `rndr_app`, `rndr_liquid`, `rndr_chart`, `rndr_liquid_ui`, `rndr_canvas`, `rndr_canvas_ui`, `rndr_render`, `rndr_media`, `rndr_browser`, and `rndr`. First crates.io publish for `rndr_liquid`, `rndr_chart`, `rndr_liquid_ui`, `rndr_canvas`, `rndr_canvas_ui`, `rndr_media`, and `rndr_browser`. Examples, including Desktop Workshop, `source-session`, `titlebar`, and `lifecycle`, stay `publish = false`. Minimum Rust version is **1.95** (`AtomicU64::try_update` in `rndr_core`). 0.5.0 is a 0.y release, not a 1.0 stability promise. See [package policy](docs/ui-status.md#package-policy).

### New publishable crates and facade features

- `rndr_liquid`: headless Liquid Markdown grammar. Component fences parse to typed blocks; anything that does not parse stays a code fence.
- `rndr_chart`: ten chart families (bar, line, area, pie, donut, radar, radial, scatter, combo, heatmap) laid out headlessly and painted with `rndr_paint`.
- `rndr_liquid_ui`: mounts Liquid blocks in markdown host slots with `rndr_ui` controls and `rndr_chart` paint surfaces, behind a `LiquidHost`.
- `rndr_canvas`: headless canvas documents (ink, text, shapes, lines, images, groups, frames), transactions with undo/redo, geometry, and storage. Reads Medousa Create v3 scenes and writes `rndr-canvas` v1.
- `rndr_canvas_ui`: paints and edits canvas documents: scene painter, headless editor, overlay, `CanvasView`, toolbar and layers panels.
- `rndr_media`: native video and audio `Player` (GStreamer on Linux, AVFoundation on macOS). Video frames go to a `FrameSurface` for `SurfaceView`. Optional facade feature `media`, off by default.
- `rndr_browser`: optional embedded browser, facade feature `browser`, off by default. Ordered immediately before `rndr` because the optional dependency is resolved even when the feature is off. Enabling it does not enable `dialog`.
  - macOS WKWebView: show, hide, navigate, title, URL, load outcome, back/forward, downloads and file-input intents as host answers. Client rects are logical points from the top-left of the parent. Server-trust challenges use the system certificate check; other authentication and 401/407 responses are cancelled. Find and script stay unsupported. Native cells stay unverified.
  - Windows WebView2: same host session contract. Uses an already installed runtime; a missing runtime is `BrowserError::RuntimeMissing`. The crate does not download or bundle one.
  - Linux WebKitGTK on an X11 parent: same host session. A winit Wayland surface cannot host the GTK widget; a missing display is `BrowserError::Prerequisite`.
- Facade optional features `chart`, `liquid` (enables `chart`), `canvas`, `media`, and `browser`, all off by default.

### Embedded browser, media, and surfaces

- `FrameSurface` and `SurfaceView` for latest-wins video frames, with fit modes for embedding media in layout.
- Media controls: play, pause, seek, rate, looping, mute; state, time, duration, natural size; `position()` as a `Live<f32>`; worker-thread wakers for state changes.
- `rndr::media::Recorder` records the default input: WAV, Ogg Opus or FLAC on Linux (GStreamer) and AAC (`.m4a`) or WAV on macOS (`AVAudioRecorder`), with pause, resume, cancel, elapsed time, a `Live<f32>` input level, and macOS microphone permission checks/requests. Windows recording is not claimed. See [`rndr_media`](crates/rndr_media/README.md).

### Window chrome, launches, links, and the app icon

- Custom window chrome: `WindowConfig::titlebar: Some(Titlebar::new(40.0))` draws an app titlebar. On macOS the content runs under a transparent title bar with traffic lights centred in the band (or placed with `Titlebar::traffic_lights`); `WindowChrome::leading` reports their width. On Windows and Linux the native frame is removed, `rndr_ui::window_controls` draws minimize/maximize/close, and a resizable window gets 6 pt resize edges with matching cursors. `WindowDrag` moves the window on press while nested buttons and fields keep their presses; double-click maximizes (or follows the macOS setting); right-click opens the window menu on Windows. `WindowConfig::backdrop` asks for Mica, Acrylic or Tabbed on Windows 11 and vibrancy on macOS when the window is `transparent`. Linux X11 is tested natively; macOS and Windows are compile-checked only. On macOS, AppKit titlebar drag no longer moves the window from buttons in a custom band. `cargo run -p titlebar` shows them.
- Single-instance launches, incoming links, Dock reopen, and the app icon: `rndr_render::single_instance(id)` keeps one process per user (a later launch hands arguments to the first and returns `false`; macOS already keeps one process). The primary window's world gets `UrlOpened` for each `myapp://…` link and `Reopened` for a launch without a link or a macOS Dock click, after the runner shows and focuses that window. Links pass through unchecked. `set_app_icon(png_or_jpeg)` sets the Dock icon on macOS and each window's icon on Windows and X11. Linux X11 is tested natively; macOS and Windows are compile-checked only. `cargo run -p lifecycle` shows them.

### Browser (wasm32) text input and IME

- While a text field has focus in the wasm32 WebGPU runner, rndr focuses a hidden `<textarea>` at the caret: keys still reach winit, composition becomes IME preedit and commit, and the browser `paste` event puts the other app's plain text and HTML on the clipboard before paste runs, without a permission prompt. Tested in Chrome on Linux only; the bundled fonts have no CJK glyphs. Other browsers are untested.

### Core, layout, paint, and the desktop runner

- Richer layout: align, justify, per-side padding, max size, aspect ratio, absolute children, wrap, grid, sticky headers, and shift-wheel horizontal scrolling. Hug labels stay within `MaxSize`/`AspectRatio`.
- SVG decoding and rounded, feathered subtree clips. Subtree blur and backdrop blur with motion and live bindings.
- GPU effect slots: application wgpu passes in paint order with an optional backdrop.
- Live values: thread-safe bindings to opacity, offset, scale, fill, rect, text, border, shadow and gradient colours, plus `LiveText` labels. Live-only frames skip idle work; redraws stop while the OS minimizes or covers a window.
- Colour animation, keyframes, size motion, press scale, scroll glides, fling, rubber-banding, and shared-element flights.
- OpenType features, variable axes, strikethrough, and selectable labels. Structured documents gain underline, strike, code marks, atomic mention pills, safe HTML import/export, and HTML clipboard round-trips with composer keys.
- Secondary gesture: right-click, macOS Control-click, Menu key, and Shift+F10. Drawn context and popup menus in `rndr_ui::menu`, with point and beside placement and nested popup scopes. Native app menu bar on macOS and Windows through `muda` (`menubar` path).
- OS basics: open the default browser for a URL, CSS cursor set, system appearance, and reduced motion.
- Range and multiple selection on lists and tables. `None` and `Single` still publish `Selected(Option<ItemId>)`; `Multiple` and `Range` emit a set-changed event with no id list. See [selection modes](docs/selection-modes.md).
- `FileHover` and `FileDrop` carry `position: Option<[f32; 2]>` in logical points. The desktop runner follows winit 0.31.0-beta.4 drag events: client physical pixels are divided by the window scale; every path in one transfer shares that point. A callback with no point leaves the stored point unchanged. A non-finite point clears it. A path list is applied only for the fetch still outstanding on the active drag. `FileHoverCancel` still clears every hovered path. Wayland drag events are not accepted. `accesskit_winit` 0.34 is still built on winit 0.30, so the accesskit feature uses a local adapter. See [file drop](docs/file-drop.md).
- Windows pen and eraser input follows winit tablet-tool pointer and button events: motion, tip contact and release, pressure, tilt, and twist. The macOS pen monitor is unchanged and does not run on Windows. No tablet session was run.
- Linux screen-reader bounds use the window's outer position plus the window-relative surface offset.
- A dragged file URI keeps its platform path. Windows `file://server/share/...` stays a UNC path. On Unix, `file:///C:/notes.txt` stays `/C:/notes.txt`, and a percent-encoded non-UTF-8 byte stays in the path.
- Optional wasm32 WebGPU browser runner for `rndr_render` (`examples/web`). The example stays unpublished.

### Dependencies and packaging

- `pulldown-cmark` minimum raised to **0.13.6** (RUSTSEC-2026-0433). rndr's markdown parser never enabled `ENABLE_WIKILINKS`; the bump still clears the advisory.
- Lockfile picks up non-yanked `clipboard-win` **5.4.3** (Windows `arboard` path) and `async-executor` **1.14.1** (Linux accesskit/tray/`zbus` path).
- **Known limitation (Linux `browser` feature):** `glib` **0.18.5** remains via the pinned `gtk`/`webkit2gtk` **0.18** / **2.0.2** stack (`RUSTSEC-2024-0429`, unsound `VariantStrIter`). rndr_browser does not call `VariantStrIter` / `array_iter_str`. Whether transitive GTK/WebKit bindings reach those iterators is not proven here. There is no newer `webkit2gtk` release on the GTK 3 binding line that pulls `glib >= 0.20`. The optional facade `browser` feature stays off by default. Accepted for 0.5.0 with this disclosure; revisit when upstream WebKitGTK bindings move.
- Packaging dry-run and CI derive `--exclude` and the expected archive set from publishable workspace packages, and reject both missing and unexpected archives (so unpublished examples such as `titlebar` cannot enter the upload set unnoticed).

## 0.4.0

Workspace 0.4.0. `scripts/publish-crates.sh` uploads eight crates in this order: `rndr_core`, `rndr_paint`, `rndr_std`, `rndr_term`, `rndr_ui`, `rndr_app`, `rndr_render`, and `rndr`. `rndr_std` and `rndr_term` have no behavior change in this release; they publish at 0.4.0 with the others so one version resolves. Examples, including Desktop Workshop and `source-session`, stay `publish = false`. 0.4.0 is a 0.y release. It adds public API, including `rndr_ui`, `rndr_app`, and the facade features `ui` and `observe`. It is not a 1.0 stability promise. See [package policy](docs/ui-status.md#package-policy).

### Core, paint, and the desktop runner

- A `Scrollbar` drives one `Scroll` viewport, or the vertical range of a soft-wrapped editor. `apply_scrollbars` handles the pointer and keys. The thumb is at least 24 points long when the track allows it. Paint draws that thumb, and a scroll indicator stays on the visible clipped edge when an outer clip cuts the viewport. A pointer highlight on the thumb clears on release and does not take focus. `list_window` is the shared uniform-height visible range for the core list and the semantic virtual list.
- An entity with `ResolvedColor` keeps its authored color when focused. A legacy button with no `ResolvedColor` still brightens on focus.
- Experimental source sessions (`editing`) and a separate experimental structured document (`structured`). The session owns source bytes, revisions, and history. The structured tree owns typed transactions and its own history. A buffer projection is not a second undo log, and structured editing does not serialize Markdown. Directed source selections, literal search and replacement, whole-line folds, and a staged source-preserving projection are in the same experimental surface. The [source-backed editing note](docs/source-backed-editing.md) is the contract; design records under `docs/design/` are not a list of stable APIs.
- Markdown host slots. `mount_markdown_slot` binds a host-owned subtree to one block's source byte range. An insert above that range, or a streaming append after it, keeps the slot on that block. An edit that deletes the range, or overlaps it without containing it, retires the slot. After layout, the slot height is measured from the mounted subtree. `set_height` is an explicit override of that measurement. Copy still emits the original markdown. The parser does not run the host's controls.
- Opt-in close guards. With no `CloseGuard`, primary close still exits, a later window's close still removes only that window, and `Input::quit` still exits the process. With a guard, native close and quit become a request. A pending or failed guard keeps the window, including windows that are hidden or opened while the request is draining.
- Headless IME coverage for preedit, commit, cancel, and caret keys on the field, the prompt, the editor, an attached source session, and a structured document, using the strings `にほん`, `汉字`, and `مرحبا`. Those tests do not open an operating-system input method. `reading_layout` is still half an em times the character count, which is a poor column estimate for CJK and Arabic. Japanese, Chinese, Korean, and Arabic input on macOS, Windows, and a live Linux input method were not run. See [IME and complex scripts](docs/ime-complex-scripts.md).
- Native observation, feature `observe`, off by default. On Unix, after the application opts in and attests the content, the runner can record the frame it submitted and a flattened accessibility tree. There is no Windows transport. The recording is not component capture, and it is not proof that a compositor showed the frame.
- Headless component capture, the same `observe` feature. `capture` reads the offscreen viewport composite inside the target's box, so a sibling can cover it. `capture_isolated` paints that subtree alone and then crops the same box. Metadata is ids, bounds, clips, and hidden state. Accessible names are left out, including for content the host called public. Any `ObservationSensitive` entity denies the whole capture. The `rndr-capture` binary renders a declarative scene to PNG and JSON and does not open a window. This is offscreen wgpu, not a desktop screenshot. See [component capture](docs/component-capture.md).
- Hidden-window GPU startup. A window that is visible at creation waits for the device on the UI thread. A window that starts hidden creates its surface on the UI thread, then creates the adapter, device, and pipelines on an `rndr-gpu` thread. Show and focus reuse that device. `StartupTrace` records `window_ready`, `device_ready`, and `first_present`. No frame was presented while this was written, so there is no measured time-to-first-present. See [startup budget](docs/startup-budget.md).
- Overlay panel requests, checked as placement math and Win32 constants. No Wayland compositor was driven, no Windows desktop was driven, and the existing macOS panel was not launched again. `platform_support` is the table; `Unverified` means the runner sends the request and no session in this repository has shown the OS honor it.
  - Wayland: a panel asks for `zwlr_layer_shell_v1`. `Position::Center` anchors no edge. `Position::Platform` anchors the top edge. `Position::At` anchors the top-left and sets margins. The layer is `overlay` when the window is a panel or always-on-top, and `top` otherwise. Exclusive keyboard is requested only while the panel is visible and focus was requested. If the compositor does not advertise the protocol, the panel falls back to a winit toplevel. GNOME does not implement this protocol. Position, hide, focus, stacking, skip-taskbar, above-fullscreen, and all-spaces are `Unverified`. `panel_nonactivating` stays `Ignored`: the keyboard mode takes the keyboard, which is not a non-activating focus. A layer-shell panel does not publish an accesskit tree, and `zwp_text_input_v3` is not bound.
  - Windows: a panel show sets `WS_EX_NOACTIVATE`, raises with `HWND_TOPMOST`, and uses `SW_SHOWNOACTIVATE`. An explicit focus clears the no-activate bit and calls `SetForegroundWindow`. `panel_above_fullscreen` is `Unverified`. `panel_all_spaces` stays `Ignored`; Windows has no stable public API for every virtual desktop, and the undocumented shell interfaces are not called. `panel_nonactivating` stays `Ignored`. Position, hide, focus, always-on-top, and skip-taskbar stay `Supported` on the strength of the existing winit calls, which this change did not re-run on a Windows machine.
  - See [overlay windows](docs/overlay-platform.md).

### Semantic UI, the app starter, and the facade

- `rndr_ui` 0.4.0. Semantic themes, controls, retained lists and trees, a uniform-height virtual `ListView` used by the palette, data tables, a property inspector, checkbox, single-select, and multi-select. On a collection row, screen-reader Activate selects; keyboard Enter emits `Activated` and does not select. Popup and selection behavior is covered by headless tests, not by VoiceOver, Narrator, or Orca.
- `rndr_app` 0.4.0. The starter installs form navigation, scrolling, and scrollbars, and stores bounded JSON preferences. It does not depend on `rndr_ui` and the facade does not depend on it. Desktop Workshop (`examples/desktop`) is the offline example and stays unpublished. `scripts/package-desktop-macos.sh` writes `CFBundleShortVersionString` `0.1`; that string is example metadata. Native typing, IME, clipboard, VoiceOver, and signed distribution were not re-run for 0.4.0. [Desktop readiness](docs/desktop-readiness.md) records an earlier macOS session and still lists those checks as open.
- The `rndr` facade 0.4.0 re-exports the world, paint, filesystem, and window. Optional `ui` exposes `rndr::ui` with no glob into the legacy root, and depends on `rndr_ui`. Optional `observe` enables the Unix whole-window probe and headless component capture, including `rndr-capture`. Both features are off by default. `hotkey`, `tray`, `parley`, and `accesskit` stay on by default.

## 0.3.1

- Text no longer needs a background `Color` to be painted. Labels and styled text with a `Rect` now emit glyphs and text decorations even when their entity has no background. A missing `Color` leaves the background unfilled; an explicit transparent color stays transparent.
- Headless regressions cover uncolored labels through fallback and frame layout, transparent and opaque backgrounds, label and theme text colors, hidden and clipped text, text marks and caret geometry, and uncolored containers.

## 0.3.0

- Headless export takes one process-wide lock around device creation, submission, and destruction. Lavapipe faults when several threads create and destroy wgpu devices together. The queue is drained before the device is dropped.
- A drop shadow is blurred on the shape's own pixel grid, over the shape bounds plus the kernel. The grid stays fine when the view is zoomed, so the falloff does not stretch into blocks. Panning, including a pan that clips the shape, does not change the shadow. The viewport clips it only when the shadow is composited.
- Several windows on one event loop. `Session` holds one app per window, each with its own world and surface. `Desktop` sends and broadcasts `WindowMsg`, and can open another window after the loop has started. Closing the first window exits the process. Closing a later window removes only that window. Panel mode is unchanged. `examples/windows` is two windows that tell each other about a save. They sit side by side with a gap.
- `Pointers` stores every contact for the frame: kind (mouse, touch, pen, eraser), position, optional pressure, tilt, and twist, buttons, a timestamp, and the coalesced samples since the last frame. `Input.pointer` stays the primary contact, so existing widgets do not change. The mouse stays primary while that contact exists. An app calls `Pointers::set_primary` when a pen should drive those widgets. Palm rejection stays in the app.
- winit touch events write a touch contact. `Touch.force`, where the platform provides it, is pressure. Two touch contacts that are down synthesize pinch, pan, and rotation `Gesture` events. On macOS, `PinchGesture` and `RotationGesture` are the same event. A platform magnification of `0` is stored as scale `1`.
- IME preedit and commit are resolved once per frame in the field, the prompt, and the editor, so a commit is inserted once. A focused text widget allows the platform input method.
- Accessibility tree with a role and a name for the existing widgets. The `accesskit` feature, on by default, publishes it on macOS, Windows, and Linux. A `ListKeys` list is focusable and can be walked with the keyboard when no keymap context already handled those keys.
- File hover, drop, and hover-cancel events. winit 0.30 supplies them on macOS, Windows, and X11, with a path and no position. Wayland does not.
- Clipboard images: straight RGBA8, written when `image_dirty` is set and read when `want_image` is set. `None` does not clear the operating-system image.
- Native open and save dialogs behind the `dialog` feature, which is off by default. The result is `FileChosen`. Cancel leaves the path empty. Linux uses the file-chooser portal.
- Custom cursor images. `CursorStyle::Image` uses the `CursorImage` resource. `rotate_cursor` rotates pixels and the hotspot clockwise in screen space.
- `examples/pen-probe` logs pen and touch pressure. On macOS a local `NSEvent` monitor copies tablet pressure, tilt, and twist onto `PEN_ID`. On Windows a pen arrives as touch and `Touch.force` is the pressure; the kind stays touch. Neither path is verified without a tablet or a digitizer. Trackpad pressure is not a pen.
- Display list beside the quad list: paths, images, glyphs, transforms, and layers. Quads stay the fast path, and a frame with no commands presents the same way it did before.
- Vector paths. Fills use non-zero and even-odd rules. Strokes take a width, caps, joins, a dash array, and a hairline that stays one device pixel wide. Ellipse, polygon, line, and rounded-rect helpers build the path. Tessellation runs on the CPU and is cached by geometry and zoom bucket. An open subpath stays open: the next `move_to` does not close it, so a dashed gap is not filled.
- Edges of paths and layers are 4× multisampled on the offscreen target, then resolved before a blur, an opacity composite, or the quad pass. UI quads keep their signed-distance edges. A device that cannot resolve 4× draws the same mesh at one sample.
- 2D affine transforms per command, plus a root camera. Device pixels are world units times the camera scale times the viewport scale. A local map is applied before the camera, so a rotated child stays put under zoom and pan.
- PNG, JPEG, and WebP decode off the UI thread. A GPU texture cache evicts least-recently-used images to a byte budget, builds mipmaps, tiles past the device texture limit, and crops with a UV rect and rounded corners. List rows can show an image with `ImageView`. The icon is centered on the row's cross axis and clipped to the row. Samples sit on texel centers, so a linear filter does not darken the fringe.
- Group opacity, rounded-rect and path clips, and a separable Gaussian drop shadow. The shadow is two filter passes, so another effect is another pass.
- A canvas painter draws inside a `SurfaceSlot`, under the widgets in that slot.
- Offscreen export renders a world rectangle at a chosen scale to RGBA and PNG. A side longer than 8192 pixels, or an image over 32 megapixels, is rejected.
- Text exposes letter spacing, paragraph spacing, and alignment. Glyphs follow rotation and zoom. Runs at or above 64 device pixels are filled from face outlines; smaller runs stay in the atlas.
- Stroke arrowheads. [`Marker::Chevron`](crates/rndr_paint/src/path.rs) and [`Marker::Triangle`](crates/rndr_paint/src/path.rs) are drawn with the stroke but stay solid unless `dash_markers` is set, so a dash on the shaft does not break the head. `examples/canvas-scene` uses a chevron on the dashed arrow.
- [`ZoomCamera`](crates/rndr_paint/src/zoom.rs) stores wheel zoom as an integer step around the cursor that started the gesture. Ten notches in and ten notches out restore the pan and the scale exactly. A press, move, and release that arrive before the next frame pan by the full distance.
- `examples/create-view` loads a saved Create scene (schema `medousa-create` version 3) and draws shapes, lines, ink, text, images, groups, and frames. The scene types live in the example. Published crates do not depend on Medousa. `--export out.png` renders offscreen. Fixture scenes under `examples/create-view/fixtures` cover every node kind.
- `TextStyle::line_height` is an optional multiple of the font size. `None` keeps the face's own line height. Paragraph spacing is still added after a newline.
- A face with no bold or italic master is synthesized: the outline is emboldened, or skewed when the requested style is italic and the selected face is upright.
- Rotated glyph runs are filled from face outlines. When a face has no outlines, those sprites are sampled linearly. Axis-aligned runs below 64 device pixels stay on the nearest sampler.
- `ZoomCamera::drag_from` anchors a pan at the press position, so a move that arrives with the press is kept.
- Canvas underlines use the font's underline thickness, at least one device pixel, snapped to the pixel grid.
- An ink ribbon closes with the same rounded cap at both ends.
- A chevron marker is one stroke with a miter join at the tip, so the two arms meet.
- `rndr_paint`'s `highlight` feature forwards `rndr_core`'s fenced-code token colors. The markdown paint snapshot keeps a second file when that feature is on.
- A press and a release in the same frame both stay set, so a click with no gap still activates a button.
- A wheel over a list scrolls the rows and leaves the selection where it is.
- Palette row icons use the same left inset as the label, and the icon is solid through its edge.
- A rounded frame clips a child that crosses the corner.

## 0.2.0

- Embedded terminal in `rndr_term`. A PTY (ConPTY on Windows) and a VT state machine copy cells into a `MonoGrid`, and unchanged rows are not shaped again. The `rndr` feature `term` re-exports it and is off by default, so a desktop build does not link a PTY.
- Background feeds deliver values from a thread or future onto the UI thread. A burst wakes the window once, a fixed capacity applies backpressure, and an older epoch is dropped so a slow search cannot overwrite a newer query.
- Multi-line prompt. Plain Enter submits, Shift+Enter inserts a newline, and the editor reuses the single-line caret, undo, clipboard, and IME.
- Streaming markdown view. Appended tokens reuse the stable prefix of the document, and the scrollport stays pinned to the bottom until the reader scrolls away. The optional `highlight` feature colors fenced code by token class.
- Doc comments on every public item.

## 0.1.0

First published release.

- Entity world: hierarchy, components, events, tasks, and timers
- Layout in logical points, including rows, columns, clip, scroll, splits, tabs, and overlays
- Text input: caret, fields, wrapping, a gap buffer, decorations, and input-method preedit
- Paint step that walks the world and returns colored quads
- Desktop runner that opens a winit window and presents those quads with wgpu
- Text shaping and rasterization, with Inter, Noto Sans Arabic, and Noto Color Emoji bundled
- Global hotkeys on macOS, Windows, X11, and the Wayland global shortcuts portal
- Tray icon and menu on macOS, Windows, and Linux (StatusNotifierItem)
- Window commands: show, hide, focus, hide on blur, frameless panels, and always on top
- Filesystem backends for the real disk and for an in-memory tree
