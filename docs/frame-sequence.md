# Deterministic frame sequences

Feature `capture` on `rndr_render` (and the `rndr` facade) records a real UI to
an image sequence or a movie. It is off by default. It does not enable
`observe`, open a window, or link ffmpeg. The pixels come from the existing
headless [`Exporter`](../crates/rndr_render/src/export.rs): RGBA8, capped at
8192 pixels on a side and 32 million pixels. A sequence reuses that readback
texture and buffer across frames of the same size.

This is not component capture. There is no privacy attestation, metadata JSON,
or crop of one entity. The UI pass does not allocate a depth buffer.
[docs/stage.md](stage.md) is the projective pass, and the post chain that
reads it. Browser, media, and terminal views read wall time and operating-system
resources, so they are not deterministic here.

## Clock

[`CaptureApp::new`](../crates/rndr_render/src/sequence.rs) installs a
[`ManualClock`](../crates/rndr_core/src/clock.rs) at zero, a headless wake, and
an inline executor. It sets the viewport to `width / scale` by `height / scale`
points and `Viewport.scale` to `scale`. `FrameSequence` must use that same
pixel size and scale. `render_frame`'s scale is the viewport scale.

With the `parley` feature the text engine is the bundled Inter face. Without
it, headless text stays on the builtin bitmap font.

Frame `index` is presented at the nearest nanosecond to `index / fps`
(`FrameSequence::time_at`). The clock starts at zero, so frame 0 does not
advance it. Each later frame advances the clock by the exact difference of
those times. `Time.now` during that frame's update is that instant. `on_frame`
runs *before* the advance: its `time` argument is the instant the image will
sample, and `Time` still shows the previous frame. Script input there.
One-frame edges (press, release, scroll, keys, text) are cleared after each
update. Held `down`, position, and modifiers stay until the script replaces
the pointer.

Do not advance the manual clock from the script. The sequence owns it.

## Substeps

The default maximum update step is 1/120 second (`DEFAULT_SUBSTEP`). A longer
`1/fps` is split into pieces that sum to that frame's nanoseconds, at most 240
updates. Only the last update is painted and read back. Springs are closed
form, so the value at the presented time does not depend on the split. Scroll
flings and stepped physics integrate on each piece. Timers, including the
caret, fire on the substep that crosses their deadline; the image is the state
after the last substep. `with_max_substep(Duration::ZERO)` is one update per
frame, which is what the caret-phase test uses.

## Input

[`Input::push_key`](../crates/rndr_core/src/input.rs) was already the key
queue. `Input::set_pointer` replaces the pointer sample. `Input::push_scroll`
adds a wheel delta in points (positive Y moves content down). Hit testing uses
the previous frame's layout, as a normal frame does: the first presented frame
places rects, and a click on the next frame can land on them.

## Sinks

`FrameSink::write_frame` receives each image. `PngSequence` writes
`{index}` or zero-padded `{index:0N}` names into a directory, replacing files
of those names. `FfmpegPipe` spawns `ffmpeg`, from `PATH` or where Homebrew or
MacPorts install it, and writes raw RGBA to its stdin (`libx264`, yuv420p, so
width and height must be even). The movie is BT.709 and labelled so. It does not
add a build dependency. If `ffmpeg` is missing, the error is
`SequenceError::FfmpegMissing`.

## Reduced motion

`CaptureApp` publishes `SystemAppearance::default` and does not follow the
desktop portal. The caret stays visible and does not blink when
`SystemAppearance.reduced_motion` is set. That flag, and
`MotionSettings.reduced_motion`, make position, scale, and rotation jump,
give opacity a short fade, jump a scroll glide, and skip physics coasts.

## GPU textures

`Exporter::device` and `Exporter::queue` are the headless device. They do not
take the process-wide headless lock; do not submit on them while an export
method is running.

`Exporter::render_frame_texture` draws into a texture the caller can sample.
The texture, its view, the size, and the format come back as `FrameTexture`.
The exporter keeps that texture and reuses it when the size and format do not
change. The returned handle is a clone: it stays valid, but a later export of
the same slot writes into it. A pass recorded later on the same queue is
ordered after the draw. `render_frame_texture` submits and does not wait;
`read_frame_texture` copies and waits.

`FrameFormat::Srgb8` is the default 8-bit target (`Rgba8UnormSrgb` when the
adapter can blend it). `FrameFormat::Linear16` is `Rgba16Float` in linear
light. Authored sRGB is decoded on the way in, the same way an sRGB target
decodes before its hardware encode. `read_frame_texture` encodes those linear
channels back to 8-bit sRGB, alpha scaled by 255, so a `FrameSequence` sink
still receives an `RgbaImage`. `read_linear` returns the premultiplied linear
channels as `f32`. Half-float is not bit-identical to the 8-bit path.

On `Rgba16Float`, quads, text (coverage atlas plus a decoded tint), gradients,
opacity layers, blur, image filters, and the built-in effect passes run in
that linear working space. Multisample resolve is used when the format
supports 4× resolve, otherwise the frame is single-sampled. A custom
`GpuEffect` already receives `EffectSite.format` and `EffectSite.samples` and
must build its pipelines for them. `Linear16` is refused when the adapter
cannot blend `Rgba16Float`, or when the default export format had to fall
back to `Rgba8Unorm`. Video frame surfaces are sampled through an sRGB view
into the linear target; they are not part of the deterministic capture
contract. The UI target has no depth buffer. A projective pass that needs
one is [docs/stage.md](stage.md).

`FrameSequence::with_format` selects the target. `render` still writes bytes
(encoding linear frames on the way out). `render_textures` passes each
`FrameTexture` to a `GpuFrameSink`, which can sample it or read it back.

## Project and post

`render_projected` requires `FrameFormat::Linear16`. Each presented frame is
the UI texture, then `Stage::project`, then `PostChain::apply`, then the sRGB
readback into the sink. The sequence size is the UI capture. The stage and
the post chain share the output size, which may be smaller when the capture
used `Stage::SUPERSAMPLE`. `on_frame` still runs before the clock advance.
The scene callback runs after the UI texture exists and returns the camera
and the quads. The post chain's grain seed is that frame index plus
`Tonemap::seed`, not the wall clock. Pass order, defaults, and the sampleable
depth are in [docs/stage.md](stage.md). `render_projected` does not read a
`ProjectedSurface`.

## Projected surface

`render_surface` presents the `ProjectedSurface` in the world. The sequence
format is not used: the subtree is always `Linear16`. The sequence pixel size
must equal the surface capture (`width * scale` by `height * scale`), and the
sequence scale must equal the surface scale. `on_frame` still runs before the
clock advance. Edits there to the model, the lens, and the post config are
the values that frame is drawn with. The output image is the stage size.
Targets stay allocated while that size is unchanged. See
[docs/stage.md](stage.md).

## Example

```sh
cargo run -p rndr --example frame_sequence --features capture,parley -- \
  --dir frames --mp4 clip.mp4
```

The scene is a text field (click, then the letters of "Hello", caret blink),
a card that moves and fades in, and a list that is dragged and flung.
`--width`, `--height`, `--scale`, `--fps`, `--frames`, and `--reduced-motion`
override the 3840×2160, scale 2, 24 fps, 72-frame default. One of `--dir` or
`--mp4` is required.

```sh
cargo run -p rndr --example surface_sequence --features capture,parley -- \
  --still card.png --mp4 card.mp4
```

`surface_sequence` drives the same kind of shot from a `ProjectedSurface`:
the card yaws, and focus racks from the card to its near edge. The default
is 24 frames at 24 fps, stage 640×360, capture scale 2.

## Tests

```sh
cargo test -p rndr_render --features capture --lib sequence::
cargo test -p rndr_render --features capture --lib export::tests::sample_texture
cargo test -p rndr_render --features capture --lib export::tests::linear_target
```

Clock, caret, determinism, and scroll tests need a headless wgpu adapter
(llvmpipe or lavapipe in CI). They fail, rather than skip, when none is
present. They take the same process-wide headless lock as other exports.
PNG names and the missing-ffmpeg error do not need a device.
