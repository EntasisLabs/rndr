# rndr_animation

High-fidelity 2D/2.5D anime and cutscene animation engine for `rndr`.

`rndr_animation` models frame-accurate exposure sheets (1s/2s/3s), hit-stops,
time-remapping, multi-plane parallax cameras with deterministic trauma shake,
vector cel layers with sakuga FX (speedlines, slash ribbons, smears,
afterimages, and alternating-polarity impact frames), timed subtitle/audio/event
cues, shot transitions, and a full 2D skeletal rigging pipeline (forward
kinematics, analytic 2-bone IK, FABRIK chains, Verlet spring-bone secondary
physics, linear-blend skinned meshes, free-form deformation lattices, viseme
lip-sync and expressive anime face rigs, onion-skinning, skeleton debug
overlays, and reusable pose libraries).

The default build is headless and bit-deterministic: it projects directly onto
[`rndr_paint::Canvas`] and integrates with [`rndr_core::App`] and
[`rndr_paint::CanvasRegistry`] without requiring a window or GPU.

## Architecture

Each module has a clear responsibility and composes upward into `rndr_paint` and
`rndr_core`:

| Module | Responsibility |
| --- | --- |
| `math` | Deterministic 2D primitives (`Vec2`, `Transform2d`), color/alpha helpers, and seeded splitmix64/value noise. |
| `timing` | Rational `FrameRate` (`24`, `23.976`, `30`, `60`), `Cadence` (1s/2s/3s/N), `XSheet` exposures and blanks, `HitStop` freezes, monotonic `TimeRemap`, sakuga `Curve` presets, and typed `KeyTrack<T>`. |
| `camera` | Multi-plane 2.5D `StageCamera` (`ParallaxDepth::SKY` through `FOREGROUND` and screen-locked `HUD`), `CameraMotion` presets (`Static`, `Dolly`, `WhipPan`, `Track`), deterministic `TraumaShake` / `ShakeImpulse`, and `Letterbox` framing. |
| `cel` | Vector `CelShape` / `CelFrame` painting (base fill/gradient, silhouette-clipped cel shadow and rim highlight, top-layered `InkOutline`, blur/smear layers) plus `SpeedLines`, `SlashRibbon`, `SmearArc`, `paint_afterimages`, and `ImpactFrame`. |
| `cue` | Serializable `SubtitleTrack` (with Unicode-safe typewriter reveals and letterbox-safe `paint_subtitle`), `AudioTrack`, `EventTrack`, `FiredCue`, and `ShotTransition` (`Cut`, `Fade`, `Flash`, `Iris`, `WhipPan`, `SlashCut`). |
| `skeleton` | Hierarchical 2D bone graphs (`Skeleton2d`, `BoneDef`, `BoneId`, `BoneLocal`, `BoneWorld`, `Pose2d`), single-pass forward kinematics (`evaluate_world`), shortest-arc `blend_poses`, and additive layering (`apply_additive_pose`). |
| `rig` | Analytic `TwoBoneIk` (`BendDirection`), multi-bone `FabrikChain` with pole hints, fixed-substep Verlet `SpringBoneChain` / `SpringBoneConfig` (`hair`, `scarf`, `cape`) / `SpringBoneState` secondary motion, cadence-aware `PoseTrack`, and rigid `RigSlot` attachments. |
| `deform` | 2D linear-blend skinning (`DeformMesh::ribbon_strip`, `DeformMesh::quad_grid`, `SkinVertex`, `BoneWeight`, `OutlineLoop`), Catmull-Rom `Lattice2d` FFD cages (`squash_stretch`, `shear_smear`, `bulge`, `lerp`), and `MeshCel` rendering via `Canvas::triangles` with deformed vector ink outlines. |
| `lipsync` | Stepped anime `Viseme` lip-sync tracks (`LipSyncTrack::from_subtitle` for English/romaji/kana/CJK dialogue and `LipSyncTrack::from_envelope` for audio envelopes), deterministic `BlinkTrack` (`EyeState`, `EyeOverride`, `BrowMood`), `FacialExpression`, and `AnimeFaceRig` / `AnimeFaceStyle`. |
| `onion` | Past/future tinted animator onion-skinning (`OnionSkinConfig`, `onion_samples`, `paint_cel_onion_skin`), rig visualization (`SkeletonDebugStyle`, `paint_skeleton_debug` bone diamonds, joints, root halos, and IK crosshairs), and serializable `PoseLibrary` / `PoseEntry` (`blend`, `apply_additive`, tag queries). |
| `director` | Authored multi-shot `Cutscene` / `Shot` / `LayerAnimation` / `RigLayer` timelines (`AnimatedTwoBoneIk`, `AnimatedFabrikChain`, `LatticeTrack`, `FaceAttachment`) and `CutscenePlayer`, stepping time, emitting chronological `FiredCue`s, sampling `FrameSample`s, and painting complete frames onto `rndr_paint::Canvas`. |
| `stage` | `rndr_core` integration: `AnimationStage` component bound to a `SurfaceSlot`, `StagePainter` for `CanvasRegistry`, and `AnimationPlugin` (advancing players in `Schedule::Update`, waking frames while playing, syncing/retiring painters in `Schedule::PostUpdate`, and honoring `SystemAppearance::reduced_motion` / `MotionSettings`). |

Core anime timing and rigging invariants:

- **Cel cadence vs. camera smoothness**: Cel layers default to `Cadence::OnTwos`
  while camera motions (`Dolly`, `WhipPan`, `Track`) evaluate smoothly on 1s.
  `PoseTrack` and `LipSyncTrack` similarly support explicit `Cadence` holds so
  rigged characters and lip-flap stay locked to anime exposure sheets.
- **Hit-stops without post-freeze teleport**: `HitStop` holds story/effective
  action frames at the impact frame and resumes continuously afterward, while
  `ImpactClip` evaluates raw frames so 2-frame polarity inversions still strobe
  crisply during the freeze.
- **Stateless scrub-safe spring physics**: `RigLayer::evaluate` rolls Verlet
  `SpringBoneChain` physics forward deterministically from rest over a bounded
  window, so scrubbing directly to any frame via `CutscenePlayer::seek_frame`
  produces bit-identical bone transforms and `Canvas` output to sequential
  playback.
- **Reduced motion**: When `reduced_motion` is active (via `SystemAppearance`,
  `MotionSettings`, or `AnimationStage::set_reduced_motion_override`), camera
  shake zeroes out, high-energy impact frames and transitions soften into calm
  halos/fades, and `RigLayer` onion-skinning ghost passes are suppressed—while
  the live rigged character, optional `SkeletonDebugStyle` overlay, shots, cues,
  subtitles, and playback completion advance identically.

## Quick start

```rust
use std::sync::Arc;
use rndr_core::{Color, Sim, Viewport};
use rndr_paint::Path;
use rndr_animation::{
    AnimationPlugin, AnimationStage, Cadence, CelFrame, CelShape, Cutscene,
    FrameRate, InkOutline, LayerAnimation, ParallaxDepth, Shot, XSheet,
};

let mut sheet = XSheet::new();
sheet.push_cel(0, 2);

let cel = CelFrame::new().with_shape(
    CelShape::new(Path::ellipse([640.0, 360.0], [80.0, 80.0]))
        .with_fill(Color::rgb(0.95, 0.25, 0.35))
        .with_outline(InkOutline::new(Color::BLACK, 3.0)),
);

let layer = LayerAnimation::new("hero")
    .with_depth(ParallaxDepth::STAGE)
    .with_cadence(Cadence::OnTwos)
    .with_cels(vec![cel])
    .with_sheet(sheet);

let cutscene = Arc::new(
    Cutscene::new("intro")
        .with_frame_rate(FrameRate::FPS_24)
        .add_shot(Shot::new("opening", 24).with_layer(layer)),
);

let mut sim = Sim::new();
sim.world().insert_resource(Viewport::new(1280.0, 720.0));
sim.app.add_plugin(AnimationPlugin);

let entity = AnimationStage::spawn(sim.world(), cutscene);
let painted = rndr_paint::frame(&mut sim.app);
assert!(!painted.draws.is_empty());

// Drain frame-accurate ShotChanged / Audio / Event / SubtitleStarted cues:
let cues = sim
    .world()
    .get_mut::<AnimationStage>(entity)
    .expect("mounted AnimationStage")
    .take_cues();
assert!(!cues.is_empty());
```

To drive a cutscene directly without `rndr_core::App` or `CanvasRegistry`, use
`CutscenePlayer::new(cutscene)`, advance with `step(dt_secs)`, inspect with
`sample(reduced_motion)`, and paint into a `rndr_paint::Canvas` via
`paint(world, &mut canvas, viewport, reduced_motion)`.

## Running the showcase examples

### `anime_cutscene` (Wave 1 cel & sakuga FX showcase)

Renders a multi-shot cel sakuga cutscene demonstrating parallax cameras,
hit-stops, speedlines, slash ribbons, impact frames, transitions, and timed
subtitles:

```sh
# Interactive desktop window
cargo run -p rndr_animation --example anime_cutscene

# Export keyframe PNGs to a directory (offscreen)
cargo run -p rndr_animation --example anime_cutscene -- --keyframes ./out/keyframes

# Capture every frame as a PNG sequence (offscreen)
cargo run -p rndr_animation --example anime_cutscene -- --capture ./out/frames

# Render directly to an MP4 video (requires ffmpeg on PATH)
cargo run -p rndr_animation --example anime_cutscene -- --mp4 ./out/cutscene.mp4

# Preview or capture with reduced-motion mode enabled
cargo run -p rndr_animation --example anime_cutscene -- --reduced-motion
```

### `rigged_sakuga` (Wave 2 rigged character showcase)

Renders an animated 2D rigged anime fighter driven by `RigLayer` with 2-bone
limb IK, FABRIK chains, Verlet spring-bone hair/scarf/cape physics, LBS skinned
`DeformMesh` ribbons, `LatticeTrack` squash-and-stretch/smears, subtitle-synced
`AnimeFaceRig` lip-sync and blinks, plus optional onion-skinning and skeleton
debug overlays:

```sh
# Interactive desktop window
cargo run -p rndr_animation --example rigged_sakuga

# Preview with animator onion-skinning ghosts and/or bone/IK debug overlay
cargo run -p rndr_animation --example rigged_sakuga -- --onion --skeleton

# Export keyframe PNGs to a directory (offscreen)
cargo run -p rndr_animation --example rigged_sakuga -- --keyframes ./out/rig_keyframes

# Capture every frame as a PNG sequence with onion-skinning and skeleton debug
cargo run -p rndr_animation --example rigged_sakuga -- --capture ./out/rig_frames --onion --skeleton

# Render directly to an MP4 video (requires ffmpeg on PATH)
cargo run -p rndr_animation --example rigged_sakuga -- --mp4 ./out/rigged_sakuga.mp4

# Preview or capture with reduced-motion mode enabled (suppresses shake & onion ghosts)
cargo run -p rndr_animation --example rigged_sakuga -- --reduced-motion
```

Headless unit and contract tests (including Wave 1 `cutscene_contracts` and
Wave 2 `rig_contracts`) require no display or GPU:

```sh
cargo test --offline --locked -p rndr_animation
```

## Current boundaries and roadmap

- **Wave 1 (shipped)**: Headless deterministic core (`math`, `timing`, `camera`,
  `cel`, `cue`, `director`, `stage`), `rndr_paint::Canvas` vector projection,
  `rndr_core::App` / `CanvasRegistry` lifecycle, `serde` metadata serialization,
  reduced-motion compliance, and the `anime_cutscene` showcase. This crate is
  incubating (`publish = false`). It does not own window creation, audio mixing,
  or asset loading—audio and gameplay triggers are emitted as `FiredCue`s for
  the host application.
- **Wave 2 (shipped)**: 2D skeletal rigging (`skeleton`, `rig` with analytic
  `TwoBoneIk`, `FabrikChain`, Verlet `SpringBoneChain` secondary motion,
  `PoseTrack`, and `RigSlot`), weighted 2D mesh deformation (`deform` with LBS
  `DeformMesh`, `Lattice2d` FFD cages, and `MeshCel`), anime viseme lip-sync &
  facial rigs (`lipsync` with `LipSyncTrack`, `BlinkTrack`, and `AnimeFaceRig`),
  animator tooling (`onion` with `OnionSkinConfig`, `SkeletonDebugStyle`, and
  `PoseLibrary`), `RigLayer` composition inside `director`, and the
  `rigged_sakuga` showcase.
- **Wave 3 (planned)**: Optional `gpu` feature adding custom WGSL anime post-FX
  (bloom, halation, chromatic impact bursts) and procedural VFX through
  `rndr_render::GpuEffect`.
- **Wave 4 (planned)**: Hybrid 2.5D/3D `rndr_motion` bridge and
  `rndr_animation_ui` timeline / X-sheet studio tooling.
