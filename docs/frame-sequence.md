# Deterministic frame sequences

Feature `capture` on `rndr_render` (and the `rndr` facade) records a real UI to
an image sequence or a movie. It is off by default. It does not enable
`observe`, open a window, or link ffmpeg. The pixels come from the existing
headless [`Exporter`](../crates/rndr_render/src/export.rs): RGBA8, capped at
8192 pixels on a side and 32 million pixels. A sequence reuses that readback
texture and buffer across frames of the same size.

This is not component capture. There is no privacy attestation, metadata JSON,
or crop of one entity. It is also not a post-process chain: no GPU texture
target, float target, or extra pass. Browser, media, and terminal views read
wall time and operating-system resources, so they are not deterministic here.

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
of those names. `FfmpegPipe` spawns `ffmpeg` on `PATH` and writes raw RGBA to
its stdin (`libx264`, yuv420p, so width and height must be even). It does not
add a build dependency. If `ffmpeg` is missing, the error is
`SequenceError::FfmpegMissing`.

## Reduced motion

`CaptureApp` publishes `SystemAppearance::default` and does not follow the
desktop portal. The caret stays visible and does not blink when
`SystemAppearance.reduced_motion` is set. That flag, and
`MotionSettings.reduced_motion`, make position, scale, and rotation jump,
give opacity a short fade, jump a scroll glide, and skip physics coasts.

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

## Tests

```sh
cargo test -p rndr_render --features capture --lib sequence::
cargo test -p rndr_render --lib export::tests::reused_readback
```

Clock, caret, determinism, and scroll tests need a headless wgpu adapter
(llvmpipe or lavapipe in CI). They fail, rather than skip, when none is
present. They take the same process-wide headless lock as other exports.
PNG names and the missing-ffmpeg error do not need a device.
