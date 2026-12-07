# Projective stage

Feature `capture` can take a frame from
[`render_frame_texture`](../crates/rndr_render/src/export.rs) and draw it as a
flat quad. The types live in [`stage`](../crates/rndr_render/src/stage.rs),
inside `rndr_render`, not in a new crate. The quad samples a `FrameTexture` on
the exporter's device and writes a `StageFrame` of the same shape (texture,
view, size, format). A separate crate would only forward those types across a
publish boundary. An entity that owns one is
[`ProjectedSurface`](../crates/rndr_render/src/projected.rs).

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

The depth test belongs to this pass. The UI pass still has none. The hardware
depth buffer is multisampled with the colour. It cannot be sampled later: a
multisampled depth texture has no `textureSample`, and wgpu has no depth
resolve. Clip depth is also nonlinear (0 at the near plane, 1 at the far
plane), which is the wrong quantity for a circle of confusion.

The fragment shader therefore writes a second colour target, the same
`Rgba16Float` as the picture, and that target resolves with the colour. Each
covered sample stores `(distance, 1, 0, 0)`. Distance is view-space depth,
`-eye.z` for the right-handed `look_at` view. The clear is `(0, 0, 0, 0)`, so
the resolve does not pull a silhouette toward a far value: distance is red
divided by green, and a green of zero is a miss. `Stage::linear_depth` is that
resolved texture. `Stage::read_depth` reads it back. The format matches the
colour target, so it resolves exactly when the colour does.

The test is less-than, and the hardware depth is written. A nearer opaque quad
hides a farther one whichever is submitted first. Two translucent quads still
blend in submission order; submit those far to near. A fragment behind a
surface that already wrote depth is rejected, including a translucent surface
drawn earlier.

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

## Post chain

`post::PostChain` reads the `StageFrame` and `Stage::linear_depth` and writes
another `StageFrame`. Every intermediate target is premultiplied linear
`Rgba16Float`. `PostChain::read` is the only step that encodes 8-bit sRGB.
`max_channel_delta` compares those bytes; `DEFAULT_CHANNEL_TOLERANCE` (8) is
the usual limit and is not hard-coded into the passes.

The order is fixed. A pass is skipped when its slot on `PostConfig` is
`None`. The default config skips all four.

1. **Depth of field.** `Camera::circle_of_confusion` is the thin-lens radius
   in pixels: aperture diameter times
   `|focal_length * (focus - depth)| / |depth * (focus - focal_length)|`,
   divided by the sensor height `2 * focal_length * tan(fov_y / 2)` and
   multiplied by the image height. `Camera::new` starts from `Lens::closed`
   (f/1,000,000), so the radius is zero until `with_lens`. The gather is a
   golden-angle Vogel spiral, `DepthOfField::DEFAULT_TAPS` (256), clamped to
   `MAX_TAPS`. The radius is also clamped to the longer side of the
   destination. Samples behind the center pixel are dropped, so background
   colour does not bleed onto a nearer surface; a nearer sample can still
   spill onto the background. `half_resolution` runs that gather on a
   half-size target (the circle keeps the same UV radius) and bilinearly
   upsamples. It is off by default.
2. **Bloom.** A soft knee, then a half-resolution dual-filter pyramid.
   `threshold` defaults to 1 and `knee` to 0.5, so the fade starts at
   `threshold - knee`. Each downsample is a normalized 5-tap filter; the
   first level thresholds every tap. Upsamples are normalized 9-tap tents
   added onto the finer level. The composite is
   `base.rgb + bloom.rgb * intensity` with `base.a` kept. `intensity`
   defaults to 0.5, `radius` to 1, and `levels` to 5 (at most 8). The pyramid
   stops at 1×1.
3. **Subpixel mask.** Off unless `PostConfig::subpixel` is set. `Stripe`
   tints the output grid RGB and multiplies by 3 so three pixels average back
   to the source. `ApertureGrille` and `Slot` add dark gaps. `pitch` is the
   triad width in pixels (default 3). `strength` 0 is a no-op; the default
   when the pass is enabled is 1.
4. **Tonemap.** Last. Straight colour (rgb divided by coverage) goes through
   the Uncharted 2 / Hable curve, then vignette and grain, then coverage
   multiplies again. `Tonemap::DEFAULT_SHOULDER` is 0.22 and `Tonemap::WHITE`
   is 11.2, the input that maps to 1. An input of 1 stays on the slope.
   `filmic_tonemap` is that curve. Exposure defaults to 1. Vignette strength
   defaults to 0, radius to 0.75, softness to 0.45. Grain amount defaults to
   0 and size to 1 pixel. The hash mixes the pixel, the frame index, and
   `seed`. It does not read the wall clock, so the same index and seed repeat
   on the same adapter.

`PostChain::new` rejects an empty or over-cap size, the same cap as the
stage. `apply` rejects a frame of a different size with `ExportError::Mismatch`
and does not rebuild. Scratch targets, the bloom pyramid, and the optional
half-resolution buffer stay allocated while the size and the pyramid do not
change.

`FrameSequence::render_projected` is the per-frame path: UI (`Linear16`),
project, post, sRGB readback, sink. The sequence size is the UI capture. The
stage and the chain share the output size. That path does not read a
`ProjectedSurface`.

## Projected surface

`ProjectedSurface` is a component on an entity in the existing world. The
world, the hierarchy, and the layout stay in `rndr_core`. The node lives in
`rndr_render` because the stage, the camera, and the post chain are
capture-only types in this crate, and this crate already depends on the core.
The other way around would make the core depend on the renderer. The private
`surface` module is the video-frame uploader, so the node is `projected`.

The component holds the stage size, the capture scale, the camera (view,
projection, and lens), the quad model, and an optional `PostConfig`. The
source UI is that entity and its children, painted by the existing subtree
walk into a `Linear16` texture. `draw_surface` then calls `Stage::project`
and `PostChain` and reads 8-bit sRGB. Colour stays premultiplied linear
`Rgba16Float` until that read.

`ProjectedSurfacePlugin` inserts `SurfaceTargets`. `draw_surface` inserts the
same resource when the plugin was not added. Each live surface keeps one
stage and one chain. They are replaced only when the stage size changes.
Removing the component, or despawning the entity, drops that pair on the next
draw. When several surfaces are alive, the lowest entity index is presented
and the others are not drawn. No live surface returns
`SequenceError::NoSurface`.

`FrameSequence::render_surface` calls `draw_surface` once per presented
frame. `on_frame` runs first, on the manual clock, so a script can change
the model, the lens, or the post config and that frame shows the change.
The sequence pixel size must equal the surface capture (`width * scale` by
`height * scale`) and the sequence scale must equal the surface scale,
because that is the viewport the subtree was laid out in. The output image
is the stage size. Grain still comes from the frame index and the tonemap
seed.

A build without `capture` does not include the module. There is no audio.

## Example

```sh
cargo run -p rndr --example projected_frame --features capture,parley -- \
  --output tilted.png
```

The example records one UI frame at `Stage::SUPERSAMPLE`, yaws it, and writes
a PNG. The PNG is premultiplied, top row first. `--width` and `--height` are
the stage size (default 960×540). The capture is twice that.

```sh
cargo run -p rndr --example lens_sequence --features capture,parley -- \
  --stills stills --frames 48 --fps 24
```

`lens_sequence` racks focus across 48 frames at 24 fps and runs the post
chain. `--dir` writes a PNG sequence and `--mp4` pipes raw frames to ffmpeg
when it is on `PATH`. `--stills` writes three PNGs of one frame: no post,
depth of field only, and the full chain. `--width` and `--height` are the
stage (default 640×360). The UI capture is twice that. That example builds
the quads by hand. It does not use `ProjectedSurface`.

```sh
cargo run -p rndr --example surface_sequence --features capture,parley -- \
  --still card.png --mp4 card.mp4 --frames 24 --fps 24
```

`surface_sequence` is the same card, placed by a `ProjectedSurface`. Each
frame yaws the quad and racks focus from the card to its near edge. The post
chain matches `lens_sequence`. `--still` writes the middle frame. `--mp4`
pipes the stage-sized frames to ffmpeg. `--width` and `--height` are the
stage (default 640×360). The capture is twice that, and the sequence is that
capture. One of `--still` or `--mp4` is required.
