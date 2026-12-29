# rndr_animation

High-fidelity 2D/2.5D/3D anime and cutscene animation engine for `rndr`.

`rndr_animation` models frame-accurate exposure sheets (1s/2s/3s), hit-stops,
time-remapping, multi-plane parallax cameras with deterministic trauma shake,
vector cel layers with sakuga FX (speedlines, slash ribbons, smears,
afterimages, and alternating-polarity impact frames), timed subtitle/audio/event
cues, shot transitions, a full 2D skeletal rigging pipeline (forward kinematics,
analytic 2-bone IK, FABRIK chains, Verlet spring-bone secondary physics,
linear-blend skinned meshes, free-form deformation lattices, viseme lip-sync
and expressive anime face rigs, onion-skinning, skeleton debug overlays, and
reusable pose libraries), headless keyframed anime shader tracks, optional WGSL
GPU post-FX, procedural VFX, and 3D cel/toon shaders, a hybrid 2.5D/3D anime
director over `rndr_motion` and `rndr_character`, and one-call deterministic
RGBA/PNG/MP4 export.

The default build is headless and bit-deterministic: it projects directly onto
[`rndr_paint::Canvas`] and integrates with [`rndr_core::App`] and
[`rndr_paint::CanvasRegistry`] without requiring a window or GPU.

## Feature flags

| Feature | Dependencies | Capabilities |
| --- | --- | --- |
| *(default)* | `rndr_core`, `rndr_paint`, `serde` | 100% headless core engine: timing, parallax cameras, cel/sakuga layers, 2D IK/spring rigs, skinned meshes, lip-sync, cues, `director`, `stage`, and headless `fx_params` tracks (`AnimePostTrack`, `AnimeVfxTrack`, `Cel3dTrack`). |
| `gpu` | `rndr_render` | Custom WGSL [`rndr_render::GpuEffect`] passes: `AnimePostEffect` (`anime_post.wgsl`), `AnimeVfxEffect` (`anime_vfx.wgsl`), `AnimeCel3dEffect` (`anime_cel3d.wgsl`), thread-safe parameter handles, and `AnimationGpuPlugin` auto-mounting full-bleed `EffectSlot` overlays per `AnimationStage`. |
| `export` | `gpu`, `rndr_render/capture` | One-call deterministic offscreen rendering & export: `CutsceneExportConfig`, `render_frame_rgba`, `export_keyframes`, `export_png_sequence`, and `export_mp4` (via `ffmpeg`). |
| `scene3d` | `gpu`, `rndr_motion`, `rndr_character` | Hybrid 2.5D/3D anime director: `CharacterCue`, `Character3dActor`, `Shot3dBackdrop` (3D characters stepped on 2s + hit-stop freezes + smooth `Sequencer` camera rails), `HybridStage3d`, and `AnimationScene3dPlugin`. |

## Architecture

Each module has a clear responsibility and composes upward into `rndr_paint`,
`rndr_core`, and (optionally) `rndr_render`, `rndr_motion`, and `rndr_character`:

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
| `fx_params` | Headless, serializable shader parameter models and keyframe tracks: `AnimePostParams` / `AnimePostKey` / `AnimePostTrack` (`CLEAN`, `CINEMA_BLOOM`, `SAKUGA_ACTION`, `IMPACT_SHOCKWAVE`, `MANGA_SCREENTONE`), `AnimeVfxParams` / `AnimeVfxKey` / `AnimeVfxTrack` (`NONE`, `KI_CHARGE`, `ENERGY_BEAM`, `SHOCKWAVE_BURST`), and `Cel3dParams` / `Cel3dKey` / `Cel3dTrack` (`OFF`, `GUILTY_ANIME`, `SOFT_THEATRICAL`, `NOIR_MANGA`), with range sanitization and `for_reduced_motion()` accessibility transforms. |
| `director` | Authored multi-shot `Cutscene` / `Shot` (with `Shot::with_post_fx` and `Shot::with_vfx`) / `LayerAnimation` / `RigLayer` timelines (`AnimatedTwoBoneIk`, `AnimatedFabrikChain`, `LatticeTrack`, `FaceAttachment`) and `CutscenePlayer`, stepping time, emitting chronological `FiredCue`s, sampling `FrameSample`s (including `post_fx` and `vfx`), and painting complete frames onto `rndr_paint::Canvas`. |
| `stage` | `rndr_core` integration: `AnimationStage` component bound to a `SurfaceSlot` (exposing `post_fx`, `vfx`, `sync_fx_params`, and deterministic `vfx_effect_slot_id` / `post_effect_slot_id`), `StagePainter` for `CanvasRegistry`, and `AnimationPlugin` (advancing players in `Schedule::Update`, waking frames while playing, syncing/retiring painters in `Schedule::PostUpdate`, and honoring `SystemAppearance::reduced_motion` / `MotionSettings`). |
| `gpu` *(feature `gpu`)* | Custom WGSL `GpuEffect` shaders and plugin: `AnimeCel3dEffect` / `AnimeCel3dHandle` (`anime_cel3d.wgsl`: quantized cel luminance banding, color-keyed shadows & highlights, chroma boost, 3×3 Sobel ink outlines, backlit silhouette rim boost), `AnimeVfxEffect` / `AnimeVfxHandle` (`anime_vfx.wgsl`: premultiplied-alpha radial speedlines on 2s, turbulent rising ki/spirit aura, anamorphic energy beam/flare, expanding plasma shockwave ring), `AnimePostEffect` / `AnimePostHandle` (`anime_post.wgsl`: shockwave UV refraction, radial zoom blur, chromatic aberration, 12-tap dual-ring halation bloom, 45° manga screen-tone halftone dots, high-contrast ink impact invert, vignette, 35mm cel grain), and `AnimationGpuPlugin`. |
| `scene3d` *(feature `scene3d`)* | Hybrid 2.5D/3D anime director over `rndr_motion` and `rndr_character`: `CharacterCue`, `Character3dActor`, `Shot3dBackdrop`, `HybridStage3d`, `HybridStageEntities`, and `AnimationScene3dPlugin`. |
| `export` *(feature `export`)* | Deterministic offscreen renderer & export helpers: `CutsceneExportConfig`, `render_frame_rgba`, `export_keyframes`, `export_png_sequence`, and `export_mp4`. |

### Hybrid 2.5D/3D compositing stack (`scene3d`)

`HybridStage3d::spawn` assembles a single full-bleed 4-layer hybrid stack in
exact back-to-front paint order, so cel-shading and Sobel ink outlines stylize
only the 3D world while 2D sakuga overlays stay razor-sharp on top:

```text
  Layer 4 (top)   AnimationGpuPlugin      anime_vfx.wgsl (speedlines/ki/beam/ring)
                                          -> anime_post.wgsl (bloom/shockwave/halftone/ink invert)
                        ▲
  Layer 3         AnimationStage          Transparent-background 2D cels, 2D IK rigs,
                                          SlashRibbon, SmearArc, SpeedLines, ImpactFrame, subtitles
                        ▲
  Layer 2         AnimeCel3dEffect        anime_cel3d.wgsl (quantized toon luminance bands,
                                          color-keyed shadows/highlights, 3x3 Sobel ink outlines)
                        ▲
  Layer 1 (base)  rndr_motion::Viewport   3D rndr_character::Person actors, props, floor, sky,
                                          and Sequencer 3D camera rails
```

Core `scene3d` building blocks:

- **`CharacterCue` & `Character3dActor`**: Declaratively place procedural
  `rndr_character::Person` actors or shared `Arc<rndr_motion::Model>` assets
  into a `rndr_motion::Project` with world placement (`.at(...)`), Y-axis yaw
  (`.with_yaw(...)`), and case-insensitive animation clip cues (`"Slash"`,
  `"Idle"`, `"Run"`, `"Punch"`, etc.).
- **`Shot3dBackdrop`**: Binds a 3D `rndr_motion::Document`, optional
  `rndr_motion::Sequencer` camera rail, and keyframed `Cel3dTrack` to a cutscene
  shot. Characters step on `Cadence::OnTwos` by default and freeze cleanly
  during `HitStop` windows while `Sequencer` cameras glide on `Cadence::OnOnes`.
- **`Cel3dParams` & `Cel3dTrack`**: Headless, serializable parameters and
  keyframe tracks for `anime_cel3d.wgsl` with built-in presets:
  `Cel3dParams::OFF`, `Cel3dParams::GUILTY_ANIME`, `Cel3dParams::SOFT_THEATRICAL`,
  and `Cel3dParams::NOIR_MANGA`.
- **`HybridStage3d` & `AnimationScene3dPlugin`**: Mounts, synchronizes, and
  retires the `rndr_motion::Viewport` and `AnimeCel3dEffect` `GpuEffects`
  entries in `Schedule::PostUpdate` alongside `AnimationPlugin` and
  `AnimationGpuPlugin` (automatically switching `Cel3dParams::OFF` on pure-2D
  shots without a 3D backdrop). Author 3D-backed shots with
  `Shot::with_background(Color::TRANSPARENT)`.

Core anime timing, rigging, and GPU FX invariants:

- **Cel cadence vs. camera smoothness**: Cel layers default to `Cadence::OnTwos`
  while camera motions (`Dolly`, `WhipPan`, `Track`) evaluate smoothly on 1s.
  `PoseTrack` and `LipSyncTrack` similarly support explicit `Cadence` holds so
  rigged characters and lip-flap stay locked to anime exposure sheets.
- **Hit-stops without post-freeze teleport**: `HitStop` holds story/effective
  action frames at the impact frame and resumes continuously afterward, while
  `ImpactClip`, `AnimePostTrack`, and `AnimeVfxTrack` evaluate raw frames so
  2-frame polarity inversions and GPU ink impact punches strobe crisply during
  the freeze.
- **Stateless scrub-safe spring physics**: `RigLayer::evaluate` rolls Verlet
  `SpringBoneChain` physics forward deterministically from rest over a bounded
  window, so scrubbing directly to any frame via `CutscenePlayer::seek_frame`
  produces bit-identical bone transforms and `Canvas` output to sequential
  playback.
- **Headless shader authoring with automatic GPU wiring**: Shots author
  `AnimePostTrack` and `AnimeVfxTrack` via `Shot::with_post_fx` and
  `Shot::with_vfx` in the default headless build. Adding `AnimationGpuPlugin`
  (with feature `gpu`) automatically mounts both `EffectSlot` overlays in paint
  order (canvas -> procedural `AnimeVfxEffect` -> backdrop-reading
  `AnimePostEffect`) and skips inactive passes at zero GPU draw cost.
- **Reduced motion**: When `reduced_motion` is active (via `SystemAppearance`,
  `MotionSettings`, `AnimationStage::set_reduced_motion_override`, or
  `CutsceneExportConfig::with_reduced_motion(true)`), camera shake zeroes out,
  high-energy CPU impact frames and transitions soften into calm halos/fades,
  `RigLayer` onion-skinning ghost passes are suppressed,
  `AnimePostParams::for_reduced_motion` zeroes shockwave UV distortion and ink
  inversion while calming blur/chromatic split/grain (preserving gentle bloom,
  halftone, and vignette), and `AnimeVfxParams::for_reduced_motion` softens
  speedlines/shockwaves and freezes flicker phase—while the live character,
  shots, cues, subtitles, and playback completion advance identically.

## Quick start

### Headless cutscene playback (default features)

```rust
use std::sync::Arc;
use rndr_core::{Color, Sim, Viewport};
use rndr_paint::Path;
use rndr_animation::{
    AnimationPlugin, AnimationStage, AnimePostParams, AnimePostTrack, AnimeVfxParams,
    AnimeVfxTrack, Cadence, CelFrame, CelShape, Cutscene, FrameRate, InkOutline,
    LayerAnimation, ParallaxDepth, Shot, XSheet,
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
        .add_shot(
            Shot::new("opening", 24)
                .with_layer(layer)
                .with_vfx(AnimeVfxTrack::constant(AnimeVfxParams::KI_CHARGE))
                .with_post_fx(AnimePostTrack::constant(AnimePostParams::CINEMA_BLOOM)),
        ),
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

### Live GPU shader playback & one-call export (`gpu` / `export` features)

With `--features gpu`, register `AnimationGpuPlugin` alongside `AnimationPlugin`
on your `rndr_core::App` to render `anime_vfx.wgsl` and `anime_post.wgsl`
automatically over every `AnimationStage`. With `--features export`, render
keyframes, PNG sequences, or MP4 movies directly:

```rust,ignore
use std::path::Path;
use std::sync::Arc;
use rndr_animation::export::{export_keyframes, export_mp4, CutsceneExportConfig};

let config = CutsceneExportConfig::new(1280, 720)
    .with_fps(24.0)
    .with_gpu_fx(true);

export_keyframes(
    Arc::clone(&cutscene),
    &[("opening.png", 12.0), ("impact.png", 50.0)],
    Path::new("./out/keyframes"),
    &config,
)?;
export_mp4(Arc::clone(&cutscene), Path::new("./out/cutscene.mp4"), &config)?;
```

To drive a cutscene directly without `rndr_core::App` or `CanvasRegistry`, use
`CutscenePlayer::new(cutscene)`, advance with `step(dt_secs)`, inspect with
`sample(reduced_motion)`, and paint into a `rndr_paint::Canvas` via
`paint(world, &mut canvas, viewport, reduced_motion)`.

## Running the showcase examples

### `hybrid_3d_anime` (Wave 4 hybrid 3D cel-shaded anime showcase)

Demonstrates the full 4-layer Wave 4 pipeline: 3D rigged `rndr_character::Person`
actors placed via `Character3dActor` and directed with `Shot3dBackdrop` on
`Cadence::OnTwos` + `HitStop` freezes, smooth `rndr_motion::Sequencer` camera
rails on 1s, real-time `anime_cel3d.wgsl` toon banding + Sobel ink outlines
(`GUILTY_ANIME` / `NOIR_MANGA`), transparent-background 2D sakuga slashes and
speedlines, and `AnimationGpuPlugin` VFX + Post-FX passes on top:

```sh
# Interactive desktop window with live 3D cel-shaded anime rendering
cargo run -p rndr_animation --features scene3d,export --example hybrid_3d_anime

# Export hybrid 3D + 2D cel-shaded storyboard keyframe PNGs
cargo run -p rndr_animation --features scene3d,export --example hybrid_3d_anime -- --keyframes ./out/hybrid_keyframes

# Compare against raw PBR 3D output (Cel3dParams::OFF) in live window or keyframes
cargo run -p rndr_animation --features scene3d,export --example hybrid_3d_anime -- --raw-3d
cargo run -p rndr_animation --features scene3d,export --example hybrid_3d_anime -- --raw-3d --keyframes ./out/hybrid_raw_3d
```

For an interactive timeline, multi-track X-sheet, live inspector, and GPU look
switcher built on top of `rndr_animation`, see the companion studio crate
[`rndr_animation_ui`](../rndr_animation_ui/README.md).

### `anime_gpu_fx` (Wave 3 WGSL GPU post-FX & procedural VFX showcase)

**"ASTRAL OVERDRIVE — SHADER SAKUGA"** (4 shots, 96 frames @ 24fps, 1280×720)
combines Wave 1 parallax/cel art, a Wave 2 articulated hero rig (`SpringBoneChain`
scarf, `FaceAttachment` glare + `LipSyncTrack::from_subtitle`), and every Wave 3
WGSL GPU shader pass: rising electric-cyan ki flames (`KI_CHARGE`) with halation
bloom (`CINEMA_BLOOM`), 45° printed manga halftone screen-tones
(`MANGA_SCREENTONE`), diagonal anamorphic plasma beam (`ENERGY_BEAM`) with
radial zoom blur & chromatic split (`SAKUGA_ACTION`), 2-frame `HitStop` + GPU
high-contrast ink impact invert (`impact_invert: 0.92`), synchronized expanding
plasma ring (`SHOCKWAVE_BURST`) + UV refraction shockwave (`IMPACT_SHOCKWAVE`),
and a calm `CINEMA_BLOOM` aftermath with centered `TitleCard`:

```sh
# Interactive desktop window with live WGSL GPU shaders
cargo run -p rndr_animation --features export --example anime_gpu_fx

# Export 8 showcase keyframe PNGs (includes dedicated reduced-motion comparison)
cargo run -p rndr_animation --features export --example anime_gpu_fx -- --keyframes ./out/gpu_keyframes

# Capture the full 96-frame PNG sequence (supports --frames N, --reduced-motion, --no-gpu-fx)
cargo run -p rndr_animation --features export --example anime_gpu_fx -- --capture ./out/gpu_frames

# One-call H.264 MP4 export via ffmpeg (supports --frames N, --reduced-motion, --no-gpu-fx)
cargo run -p rndr_animation --features export --example anime_gpu_fx -- --mp4 ./out/astral_overdrive.mp4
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

### Verification commands

Headless unit and contract tests (Wave 1 `cutscene_contracts`, Wave 2
`rig_contracts`, and headless `fx_params` tests) require no display or GPU:

```sh
cargo test --offline --locked -p rndr_animation
```

Full GPU shader & offscreen export contract tests (including `gpu_contracts`
and `export` verification):

```sh
cargo test --offline --locked -p rndr_animation --features export
```

Hybrid 3D cel-shading & compositing GPU pixel contract tests (Wave 4
`hybrid3d_contracts` plus all unit and integration suites):

```sh
cargo test --offline --locked -p rndr_animation --features scene3d,export --test hybrid3d_contracts
cargo test --offline --locked -p rndr_animation --all-features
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
- **Wave 3 (shipped)**: Headless keyframed shader parameter tracks (`fx_params`:
  `AnimePostTrack`, `AnimeVfxTrack`), optional `gpu` feature (`AnimationGpuPlugin`,
  `AnimePostEffect`/`anime_post.wgsl` bloom/halation/chromatic/shockwave/halftone/ink-impact,
  and `AnimeVfxEffect`/`anime_vfx.wgsl` procedural speedlines/ki-aura/energy-beam/shockwave-ring),
  optional `export` feature (`CutsceneExportConfig`, `render_frame_rgba`,
  `export_keyframes`, `export_png_sequence`, `export_mp4`), `gpu_contracts`
  verification, and the `anime_gpu_fx` showcase.
- **Wave 4 (shipped)**: Hybrid 2.5D/3D anime director (`scene3d` feature:
  `CharacterCue`, `Character3dActor`, `Shot3dBackdrop`, `HybridStage3d`,
  `AnimationScene3dPlugin`), `Cel3dParams` / `Cel3dTrack` and `AnimeCel3dEffect`
  (`anime_cel3d.wgsl` toon luminance banding + 3×3 Sobel ink outlines + backlit
  rim highlights), `hybrid3d_contracts` GPU pixel verification, the
  `hybrid_3d_anime` showcase, and the companion interactive timeline / X-sheet
  studio crate [`rndr_animation_ui`](../rndr_animation_ui/README.md).
