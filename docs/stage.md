# Projective stage

Feature `capture` can take a frame from
[`render_frame_texture`](../crates/rndr_render/src/export.rs) and draw it as a
flat quad. The types live in [`stage`](../crates/rndr_render/src/stage.rs),
inside `rndr_render`, not in a new crate. The quad samples a `FrameTexture` on
the exporter's device and writes a `StageFrame` of the same shape (texture,
view, size, format). A separate crate would only forward those types across a
publish boundary. An entity that owns a projected surface is a later step.

## Premultiplied colour

Premultiplied alpha is the compositing contract, including this surface and
every target it writes.

The UI pass stores associated colour: red, green, and blue are already scaled
by coverage, and alpha is coverage. The stage samples that colour, blends with
source factor one and destination factor one-minus-source-alpha, and writes
associated colour into `Rgba16Float`. It does not un-premultiply on the way in
or multiply by alpha again on the way out. The clear colour is transparent
black, which is the empty premultiplied value.

`Stage::read` encodes that target to 8-bit sRGB the same way
`read_frame_texture` does. Linear channels go through the sRGB transfer. Alpha
is coverage times 255. The encoded image is still premultiplied.

`max_channel_delta` is the largest per-channel gap between two 8-bit images.
`DEFAULT_CHANNEL_TOLERANCE` is 8, the usual limit when a linear target is
compared with a native 8-bit export. Pass a different limit at the comparison.
Nothing in the API hard-codes that 8.

## Camera and quads

`Camera::perspective` takes a vertical field of view in radians, an aspect
ratio, and positive near and far distances. `Camera::orthographic` takes the
window and the same distances. `Camera::look_at` is the view. `view_projection`
is a 4×4 matrix in wgpu clip space: x and y in −1..1, y up, z in 0..1.

glam 0.30 is an optional dependency of the `capture` feature only, re-exported
as `glam` so a caller links the same version the camera uses. It is not part of
the default build. `Mat4::perspective_rh` and `Mat4::orthographic_rh` already
write wgpu's depth range (0 at the near plane, 1 at the far plane), which is
why those are used instead of the OpenGL `_gl` variants. A math crate already
in the tree would have been used instead. There wasn't one.

A `ProjectedQuad` is the unit square on z = 0, facing +Z, with its own model
matrix. UV (0, 0) is the top-left texel, matching a capture whose first row is
the top. The fragment shader receives the UV as an interpolant and the clip
position as the built-in position, so the rasterizer's perspective divide is
what makes the mapping. The vertex shader does not divide.

Only `Rgba16Float` sources are drawn. That is the `FrameFormat::Linear16`
target.

## Edges

The quad pass is multisampled. `Stage::DEFAULT_SAMPLES` is 4. On the first
draw the adapter keeps that count when `Rgba16Float` can store and resolve it
and `Depth32Float` can store it, and uses 1 otherwise. That resolve test is
`choose_samples`, the same one the exporter uses for a frame target.
`with_samples` requests a different count. `samples` reports the count the
adapter accepted, after the draw.

Colour and depth are both multisampled. The resolve target is the
single-sample `StageFrame`, and it is the texture that is reused. The
multisampled attachments are reused with it while the size and the sample
count stay the same. Resolve averages the samples. Because they are
premultiplied, that average stays premultiplied: a pixel with half its samples
on an opaque red quad and half on the clear is `(0.5, 0, 0, 0.5)`, not a
straight-alpha fringe. Alpha-to-coverage is off, so texture coverage is the
stored alpha and the geometric edge is what the samples cover.

## Depth

The depth buffer belongs to this pass. The UI pass still has none. It is
multisampled with the colour.

The test is less-than, and depth is written. A nearer opaque quad hides a
farther one whichever is submitted first. Two translucent quads still blend in
submission order; submit those far to near. A fragment behind a surface that
already wrote depth is rejected, including a translucent surface drawn earlier.

## Sampling

Each source is copied into a mip chain. The chain is reused while that texture
object is unchanged, and rebuilt in place when the frame is drawn again. Lower
levels are bilinear downsamples into their own textures, then copied into the
chain, so a pass never samples and writes the same texture. The quad samples
the chain with linear minification, magnification, and mip filtering.

`Stage::SUPERSAMPLE` is 2. `Stage::supersampled` returns the capture width,
height, and that scale. Pass them to `FrameSequence::new`. Logical points stay
the stage size, and the UI texture is twice the stage's pixel size, which is
what keeps a tilted quad from shimmering on the minified axis.

The resolved colour target, its multisampled colour, and its depth buffer are
reused while the stage size and sample count are unchanged. `Stage::new`
returns `ExportError::Empty` for a zero side and `ExportError::TooLarge` above
the export cap (8192 on a side, 32 million pixels).

## Where this stops

Depth of field, bloom, a subpixel mask, tonemap, and grain are a later pass
over this `StageFrame`. There is no scene-graph node for the quad yet, and
there is no audio.

## Example

```sh
cargo run -p rndr --example projected_frame --features capture,parley -- \
  --output tilted.png
```

The example records one UI frame at `Stage::SUPERSAMPLE`, yaws it, and writes
a PNG. The PNG is premultiplied, top row first. `--width` and `--height` are
the stage size (default 960×540). The capture is twice that.
