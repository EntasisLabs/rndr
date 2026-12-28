# Motion Studio & 3D Craft Stack Architecture

Developer architecture and API guide for the 5-wave 3D Studio, physically based rendering, procedural modeling, and game simulation stack across [`rndr_motion`](../../crates/rndr_motion/src/lib.rs), [`rndr_motion_ui`](../../crates/rndr_motion_ui/src/lib.rs), and [`rndr_game`](../../crates/rndr_game/src/lib.rs).

---

## 1. Architecture Overview & Design Invariants

### Crate & Feature-Gate Boundaries

The stack separates headless CPU simulation and authoring from GPU rendering, CAD solid kernels, and desktop studio chrome via strict Cargo feature gates:

| Crate | Profile / Feature | Dependencies Activated | Surface & Guarantees |
| --- | --- | --- | --- |
| `rndr_motion` | `--no-default-features` | Pure CPU (`glam`, `rapier3d`, `gltf`, `ufbx`, `symphonia`, `earcut`) | **100% GPU-free.** `Scene3d`, `Scene3d::pick`, `Project`/`Document` authoring, `Form`/`Sketch`, `MaterialGraph`/`MaterialPreset`, `PaintCanvas3d`, `SculptMesh`, QEM `LodChain`/`Frustum`, `Terrain`/`Foliage`, `ParticleSystem`, `Sequencer`, `AnimStateMachine`/`SpringChain`, `NavMesh`/`CrowdSim`, `SpatialMixer`, and glTF/FBX/audio decoding. |
| `rndr_motion` | `viewport` *(default)* | `dep:rndr_render` | Adds `Viewport` (`GpuEffect` registered in `rndr_render::GpuEffects` at a `rndr_core::EffectSlot`) and `SharedScene` (`Arc<Mutex<Scene3d>>`), plus all WGSL render passes (`ibl`, `shadow`, `gtao`, `lights`, `skin`, `sky`, `ssr`, `fog`, `postfx`, `bloom`, `viewport`). |
| `rndr_motion` | `design` | `dep:manifold-rust` | Adds `Bench`, `Built`, `EdgeLine`, `Problem`, and `Touch` to execute parametric `Design`/`Step` solid history. Baked solids serialize into `Document` and render without `design`. |
| `rndr_motion` | `print` | `dep:manifold-rust`, `dep:miniz_oxide` | Adds `Workshop`, `Printout`, `Trouble`, and `Fix` for boolean hole cutting, 3D-print manufacturability checks, and 3MF/STL export. |
| `rndr_motion_ui` | `--no-default-features` | `rndr_motion`, `rndr_kit`, `rndr_ui`, `cpal`, `gilrs` | Lightweight embeddable runtime: `Player`, `Stage`, `Piece`, `figure`, `PadButton`, `Rehearsal` (desktop). Builds for `wasm32`. |
| `rndr_motion_ui` | `editor` *(default)* | `dep:rndr_app`, `rndr_motion/design`, `rndr_motion/print`, `rndr_render/capture`, `rndr_render/dialog` | Full interactive 3D studio (`Editor`, `shell`, `install`, `VIEWPORT_EFFECT`) with gizmos, timeline, shape maker, CAD modeling, 3D print workbench, and standalone game/video export. |
| `rndr_game` | *(no optional features)* | `rndr_motion`, `rndr_motion_ui` (`default-features = false`), `rapier3d` | Unified game runtime (`GameWorld`, Rapier-backed `PhysicsEngine`, `Level`, `Hand`, `Player`, `Stage`, `Piece`, `Rehearsal`, `prelude::*`). |

### Cross-Platform GPU Invariants

Every rendering and post-processing pass in `rndr_motion` (`viewport` feature) obeys a strict cross-backend contract verified across **Vulkan, Metal, DirectX 12, and WebGPU**:

1. **Fullscreen-Triangle Fragment Passes Only:** All offscreen compute-like stages—IBL baking (`ibl.rs`), horizon-based GTAO + bilateral blur (`gtao.rs`), screen-space reflections (`ssr.rs`), exponential height fog + volumetric light shafts (`fog.rs`), HDR compositing, cinematic PostFX (`postfx.rs`), Karis bloom pyramid (`bloom.rs`), and final AgX composite (`viewport.wgsl`)—execute as standard render passes over fullscreen triangles. **Zero `@compute` shaders and zero storage textures** exist in the stack.
2. **Compact Uniform, Vertex & Instance Buffers:** Scene lighting and frame state are packed into compact 16-byte-aligned UBOs and vertex/instance streams (`Frame` = 168 floats; `LightsUniform` = 644 floats / 2,576 bytes for 32 local lights; `FACE_FLOATS` = 32 floats/instance; `PostFxUniform` = 60 floats).
3. **Runtime Capability Probing & Safe Fallbacks:**
   - Main HDR scene target uses `Rgba16Float` when `cx.float_color_target()` holds, falling back cleanly to `Rgba8UnormSrgb`.
   - MSAA selects `4×` when both color target and `Depth32Float` support 4 samples (`cx.can_render`), otherwise `1×`.
   - GTAO and the 1× normal/roughness + F0 G-buffer use `Rgba8Unorm` (guaranteed renderable and filterable everywhere).
   - Shadow cascades use `Depth32Float` `texture_depth_2d_array` with hardware comparison sampling (`SamplerBindingType::Comparison`), clamped to `SHADOW_SIZE.min(max_texture_dimension_2d)`.
   - Zero-cost pass skipping: unchanged skies skip IBL re-baking via bitwise `SkyParams` comparison; neutral `PostProcess::is_neutral()` bypasses `PostFx`; inactive `ssr_strength`, `ao_strength`, and `fog` bypass their respective passes; diagnostic `ViewMode`s bypass SSR, fog, bloom, and tone mapping for exact pixel readback.

---

## 2. Frame Render Graph

```mermaid
flowchart TD
    P0["Pass 0: Sky IBL Baker (ibl.rs)<br/>Cached BRDF LUT 128x128 + Irradiance 32x32x6 + 5-mip Prefiltered Specular 128x128x6"]
    P1["Pass 1: 4-Cascade Stabilized Shadow Maps (shadow.rs, csm.wgsl)<br/>texture_depth_2d_array Depth32Float, up to 2048px, lambda=0.65, texel-snapped"]
    P2A["Pass 2a: 1x Depth + Normal/Roughness + F0 G-Buffer Prepass (viewport.rs)<br/>depth_1x Depth32Float + normal_roughness_1x + f0_1x Rgba8Unorm when SSR active"]
    P2B["Pass 2b: Horizon-Based GTAO + Separable Bilateral Blur (gtao.rs)<br/>Half-res Rgba8Unorm ping-pong, radius=0.6, depth-threshold=0.025"]
    P3["Pass 3: Main MSAA HDR PBR Scene Pass (viewport.rs, viewport.wgsl, lights.wgsl, sky.wgsl, terrain.wgsl)<br/>Rgba16Float 4x MSAA -> picture.resolved<br/>Cook-Torrance GGX + Multi-Scatter IBL + Clearcoat + 32 Local Lights + 3D Paint + Terrain/Foliage + Skins + 8 ViewModes"]
    P4A["Pass 4a: Screen-Space Reflections (ssr.rs)<br/>View-space depth raymarch with true Schlick F0 Fresnel, max_roughness=0.55"]
    P4B["Pass 4b: Height Fog & Volumetric Light Shafts (fog.rs)<br/>Rgba16Float: Exponential Height Fog + Henyey-Greenstein g=0.65 + CSM Raymarch + Bilateral Blur"]
    P4C["Pass 4c-d: HDR Composite + 1x Clear/Sparks + Post Depth Supplement (viewport.rs)<br/>picture.composed: opaque + SSR + Fog -> clear/sparks with analytical height fog -> depth_1x supplement for DoF"]
    P4E["Pass 4e: Cinematic PostFX (postfx.rs)<br/>Rgba16Float: Bokeh DoF + Camera Motion Blur + CA + Vignette + Film Grain + Lift/Gamma/Gain"]
    P4F["Pass 4f: Karis-Averaged Bloom (bloom.rs)<br/>5-level Rgba16Float mip pyramid, threshold=1.1, Karis downsample + tent upsample"]
    P5["Pass 5: Final Composite (viewport.wgsl::place_fs, tonemap.wgsl)<br/>+Bloom -> Exposure EV -> Troy Sobotka AgX -> IGN Dithering"]

    P0 --> P3
    P1 --> P3
    P1 --> P4B
    P2A --> P2B
    P2B --> P3
    P2A --> P4A
    P2A --> P4B
    P3 --> P4A
    P3 --> P4C
    P4A --> P4C
    P4B --> P4C
    P4C --> P4E
    P4E --> P4F
    P4E --> P5
    P4F --> P5
```

### Pass-by-Pass Summary

| Pass | Module / Shader | Target Format | Key Mechanics |
| --- | --- | --- | --- |
| **Pass 0** | `ibl.rs`, `ibl.wgsl` | `Rgba16Float` / fallback | One-shot `128×128` GGX split-sum BRDF LUT; sky-cached `32×32×6` diffuse irradiance and `128×128×6` 5-mip prefiltered specular cubemaps (`SPECULAR_MIPS = 5`). |
| **Pass 1** | `shadow.rs`, `csm.wgsl` | `Depth32Float` `D2Array[4]` | 4 practical logarithmic/linear cascades (`CASCADE_LAMBDA = 0.65`, `CASCADE_OVERLAP = 0.1`), texel-snapped orthographic projections. Renders opaque & translucent (`thin_shadow`) shapes, `Shape::Made`, `Skin`, and `Terrain`. |
| **Pass 2** | `viewport.rs`, `gtao.rs`, `gtao.wgsl` | `Depth32Float` + `Rgba8Unorm` | 1× depth prepass (+ `normal_roughness_1x` and `f0_1x` when `ssr_strength > 0.001`) feeds half-resolution horizon-based GTAO (`WORLD_RADIUS = 0.6`, `NORMAL_BIAS = 0.0015`) and H/V edge-preserving bilateral blur. |
| **Pass 3** | `viewport.rs`, `viewport.wgsl`, `lights.wgsl`, `sky.wgsl`, `terrain.wgsl`, `skin.rs` | `Rgba16Float` (`4×` MSAA) + `Depth32Float` | Cook-Torrance GGX direct + Fdez-Agüera multi-scattering IBL + optional clearcoat lobe + up to **32 local lights** (`Point`, `Spot`, rectangular `Area` via representative-point specular). Draws opaque shapes (`FaceCanvas` / 3D `PaintCanvas3d`), skinned glTF/FBX models with morph targets, heightfield `Terrain` + wind-animated instanced `Foliage` (up to 12,000 tufts), `Sky`/ground/`Floor::Grid`, depth-sorted translucent geometry, and billboard `Spark`s. Supports all 8 `ViewMode`s: `Lit`, `Unlit`, `Clay`, `Normals`, `Material`, `AmbientOcclusion`, `Cascades`, `Wireframe`. |
| **Pass 4** | `ssr.rs`, `fog.rs`, `postfx.rs`, `bloom.rs` | `Rgba16Float` | **4a SSR:** view-space raymarch over `picture.resolved`, `depth_1x`, `normal_roughness_1x`, `f0_1x`. **4b Fog:** exponential height fog + Henyey-Greenstein sun forward in-scattering (`g = 0.65`) + CSM-sampled volumetric shafts (`.rgb` premultiplied in-scatter, `.a` transmittance `T`). **4c–d Composite & Clear/Sparks:** composites opaque + SSR + fog into `picture.composed`, renders clear geometry & sparks with analytical height fog, and supplements `depth_1x` for DoF/motion blur. **4e PostFX:** alpha-aware Bokeh DoF, camera-velocity motion blur (reset on `Scene3d::camera_cut`), chromatic aberration, vignette, film grain, Lift/Gamma/Gain + temperature/tint. **4f Bloom:** 5-level Karis-averaged downsample/upsample pyramid (`LEVELS = 5`, threshold `1.1`). |
| **Pass 5** | `viewport.wgsl`, `tonemap.wgsl` | Window surface format | Adds 4-tap bloom spill onto final HDR color, applies photographic `Scene3d::exposure` (`exp2(ev)`), tone-maps HDR via Troy Sobotka **AgX** (`agx_tonemap_preserve_sdr` with row-normalized inset/outset matrices & 6th-order contrast polynomial), and applies **Interleaved Gradient Noise (IGN) dithering** (`ign_dither`) prior to sRGB output. |

---

## 3. Subsystem Quick-Reference Table (Waves 1–5)

| Wave | Module / Crate | Feature Gate | Key Public Types (`lib.rs`) | Responsibility |
| --- | --- | --- | --- | --- |
| **Wave 1** | `rndr_motion::{scene, document, gizmo, history, track, clip, form, model, fbx, borrow, morph, reach, sound}` | *(always)* | `Scene3d`, `OrbitCamera`, `Light`, `Look`, `Cube`, `Face`, `FaceCanvas`, `Shape`, `Sky`, `SkyKind`, `Floor`, `ViewMode`, `Project`, `Document`, `Object`, `ObjectId`, `Edit`, `Form`, `Sketch`, `Model`, `Motions`, `Gizmo`, `Tool`, `Track`, `Key`, `Ease`, `Clip`, `Play`, `Role`, `Sound`, `SoundTrack`, `Spark`, `Speck` | Core GPU-free 3D scene graph, picking, keyframe animation, undo/redo, 2D-to-3D solid forms, skeletal glTF/FBX + morph targets, IK (`Edit::Reach`), audio decoding, and gameplay simulation. |
| **Wave 1** | `rndr_motion::{ibl, shadow, gtao, bloom, sky, skin, viewport}` | `viewport` | `Viewport`, `SharedScene` | Multi-pass HDR PBR viewport effect: Sky IBL baker, 4-cascade stabilized CSM, GTAO + bilateral blur, Cook-Torrance GGX + clearcoat, Karis bloom, AgX + IGN dithering, 8 `ViewMode`s. |
| **Wave 1** | `rndr_motion::{design, print}` | `design`, `print` | `Design`, `Step`, `Bench`, `Built`, `EdgeLine`, `Problem`, `Touch`, `Workshop`, `Printout`, `Printer`, `Trouble`, `Fix` | Parametric CAD modeling step history (`design`) and 3D-printer boolean hole cutting, validation, and 3MF/STL export (`print`). |
| **Wave 2** | `rndr_motion::{lights, ssr, fog}` | Data: *(always)*; GPU: `viewport` | `LocalLight`, `LocalLightKind`, `Fog` | Up to 32 dynamic Point/Spot/Area PBR lights, screen-space reflections (`Scene3d::ssr_strength`), and exponential height fog + CSM volumetric light shafts (`Scene3d::fog`). |
| **Wave 2** | `rndr_motion::terrain` | Data/sculpt: *(always)*; GPU: `viewport` | `Terrain`, `Foliage` | Procedural and sculptable heightfield terrain (`sculpt_raise`, `sculpt_smooth`, `sculpt_flatten`, `set_resolution`) with grass/rock/snow splatting and wind-animated instanced foliage. |
| **Wave 3** | `rndr_motion::material_graph` | *(always)* | `MaterialGraph`, `MaterialPreset`, `MatNode`, `MatNodeId`, `RampStop`, `BakedPbrMaps`, `MaterialGraphError` | Procedural DAG PBR material graph (isotropic & anisotropic Perlin fBm, Voronoi, Brick, Checker, WoodGrain, ColorRamp, math ops, plus `brick_wall`, `brushed_metal`, `cobblestone`, `wood_planks`, `rusted_iron` presets) baking albedo, metallic-roughness, height, and normal maps. |
| **Wave 3** | `rndr_motion::paint3d` | CPU: *(always)*; GPU upload: `viewport` | `PaintCanvas3d`, `PaintBrush`, `PaintChannel`, `paint_pick_hit` | Multi-channel 3D PBR surface painting (albedo, metallic, roughness, height/normal) with tile-diff undo/redo and UV seam wrapping, attached via `Cube::surface_paint`. |
| **Wave 3** | `rndr_motion::sculpt` | *(always)* | `SculptMesh`, `SculptVertex`, `SculptBrush`, `SculptBrushKind`, `SculptHit` | Catmull-Clark subdivision surfaces, 8 sculpting brushes (`Draw`, `Clay`, `Inflate`, `Smooth`, `Pinch`, `Flatten`, `Grab`, `Crease`) with overlap-normalized X-symmetry, vertex masks, ray picking, undo/redo, and binary `.glb` export. |
| **Wave 3** | `rndr_motion::lod` | *(always)* | `Quadric`, `SimplifiedMesh`, `SimplifyOptions`, `simplify_mesh`, `LodChain`, `LodLevel`, `BoundingBox`, `BoundingSphere`, `Frustum` | Seam-preserving Garland–Heckbert QEM mesh simplification, auto-LOD chain generation with relative hysteresis screen-size selection, `.glb` export, and 6-plane frustum culling (`Frustum::cull_scene_cubes`). |
| **Wave 4** | `rndr_motion::postfx` | Data: *(always)*; GPU: `viewport` | `PostProcess` | Cinematic post-processing presets (`neutral`, `cinematic`, `portrait_dof`, `vintage`): alpha-aware Bokeh DoF, camera motion blur, chromatic aberration, vignette, film grain, and Lift/Gamma/Gain + temperature/tint grading. |
| **Wave 4** | `rndr_motion::sequencer` | *(always)* | `Sequencer`, `CameraRail`, `CameraShot`, `CameraTarget`, `ScalarTrack`, `ScalarKey`, `SequenceEvent`, `SequenceSample`, `TRACK_EXPOSURE`, `TRACK_FOG_DENSITY`, `TRACK_SSR_STRENGTH`, `TRACK_DOF_APERTURE`, `TRACK_LIGHT_INTENSITY` | Arc-length parameterized centripetal Catmull-Rom camera rails (`alpha = 0.5`), multi-shot cuts with FoV/DoF focus and `camera_cut` detection, event cues, and scene-bound scalar automation tracks. |
| **Wave 4** | `rndr_motion::particles` | *(always)* | `ParticleSystem`, `ParticleEmitter`, `Particle`, `EmitterShape`, `ColorGradient`, `ColorStop`, `SizeCurve`, `SizeStop`, `ParticleBurst` | Deterministic Niagara-style VFX emitters (`fire`, `smoke`, `sparks_shower`, `magic_vortex`, `snow`) with lifetime curves, per-emitter burst timing, and direct `Spark` emission. |
| **Wave 4** | `rndr_motion::spring` | *(always)* | `AnimStateMachine`, `AnimState`, `AnimClipSource`, `BlendSpace1D`, `BlendSpace2D`, `BlendSample1D`, `BlendSample2D`, `BoneMask`, `BoneTransform`, `Pose`, `SpringChain`, `SpringConfig`, `SpringNode`, `SpringCollider` | Skeletal animation state machines, 1D/2D blend spaces, masked/additive pose blending, and time-scaled Verlet secondary physics chains (`SpringConfig::hair`, `cape`, `tail`). |
| **Wave 4** | `rndr_motion::nav` | *(always)* | `NavMesh`, `NavPoly`, `NavPortal`, `NavObstacle`, `NavAgent`, `CrowdSim` | Grid/terrain/polygon navmesh generation with agent-height obstacle filtering and full-cell slope checks, A* + funnel string-pulling pathfinding, and RVO-style multi-agent crowd steering. |
| **Wave 4** | `rndr_motion::spatial_audio` | *(always)* | `SpatialMixer`, `SpatialSource`, `SourceId`, `AudioListener`, `DistanceAttenuation`, `DistanceModel`, `SoundCone`, `ReverbConfig` | Real-time 3D stereo audio mixer with per-sample ramped HRTF ITD/ILD panning, tail draining, generational source removal, Doppler shift, directional cones, and room reverb presets (`small_room`, `cathedral`, `cave`). |
| **Wave 5** | `rndr_motion_ui` | `editor` *(default)* / `--no-default-features` | `Editor`, `shell`, `install`, `VIEWPORT_EFFECT`, `Mode`, `Act`, `Start`, `Player`, `Stage`, `Piece`, `figure`, `Rehearsal`, `PadButton` | Full `rndr_kit` 3D Studio application (`editor`) with persisted SSR/Fog/Terrain/Grade/Material/Lighting edits and lightweight cross-platform/WASM embeddable game player (`--no-default-features`). |
| **Wave 5** | `rndr_game` | *(always)* | `GameWorld`, `PhysicsEngine`, `BodyId`, `BodyKind`, `BodyDesc`, `BodyState`, `ColliderShape`, `RayHit`, `SpringAnchor`, `Level`, `Hand`, `Player`, `Stage`, `Piece`, `Rehearsal`, `prelude::*` | Unified game runtime backed by Rapier 3D physics (private internal solver with terrain heightfield collisions, fixed-timestep catch-up, ray/sphere casts, and despawnable links) plus ergonomic game authoring over `rndr_motion` + `rndr_motion_ui`. |

---

## 4. Concise Rust Code Recipes

### 4.1 Procedural `MaterialGraph` → `PaintCanvas3d::from_baked` → `Cube::surface_paint`

```rust
use std::sync::Arc;
use rndr_core::Color;
use rndr_motion::{
    Cube, Face, MaterialGraph, MaterialGraphError, PaintBrush, PaintCanvas3d, PaintChannel, Scene3d,
};

fn build_painted_prop() -> Result<Scene3d, MaterialGraphError> {
    let baked = MaterialGraph::rusted_iron().bake(256, 256)?;
    let mut canvas = PaintCanvas3d::from_baked(&baked);

    // Paint a metallic scratch with raised bump across the baked PBR maps.
    let brush = PaintBrush {
        size: 0.04,
        hardness: 0.7,
        opacity: 0.9,
        color: Color::rgb(0.85, 0.87, 0.90),
        metallic: 0.95,
        roughness: 0.18,
        height: 0.25,
        channels: PaintChannel {
            albedo: true,
            metallic: true,
            roughness: true,
            height: true,
        },
    };
    canvas.begin_stroke();
    canvas.stroke([0.2, 0.3], [0.8, 0.7], &brush);

    let mut cube = Cube::default();
    cube.surface_paint.insert(Face::Front, Arc::new(canvas));

    let mut scene = Scene3d::default();
    scene.cubes.push(cube);
    Ok(scene)
}
```

### 4.2 Sculpting & QEM Auto-LOD → `.glb` Export

```rust
use rndr_core::Color;
use rndr_motion::glam::Vec3;
use rndr_motion::{LodChain, Look, SculptBrush, SculptBrushKind, SculptMesh};

fn sculpt_and_export_lod() -> Vec<u8> {
    let mut mesh = SculptMesh::subdivided_cube(2.0, 3);
    let brush = SculptBrush {
        kind: SculptBrushKind::Clay,
        extent: 0.45,
        strength: 0.4,
        symmetry_x: true,
        ..SculptBrush::default()
    };

    mesh.begin_stroke();
    mesh.apply_brush(Vec3::new(0.4, 0.3, 0.9), Vec3::Z, Vec3::ZERO, &brush);

    // Build a 3-tier QEM LOD chain and select with 5% screen-space hysteresis.
    let chain = LodChain::from_sculpt_mesh(&mesh, &[1.0, 0.5, 0.2]);
    let lod_idx = chain.select_for_distance(12.0, 0.7, 1080.0, None, 0.05);

    let look = Look {
        metallic: 0.1,
        roughness: Some(0.45),
        clearcoat: 0.25,
        ..Look::default()
    };
    chain.levels[lod_idx].mesh.to_glb("sculpt_lod", Color::WHITE, look)
}
```

### 4.3 `Sequencer` Camera Rail + `ParticleSystem` + `PostProcess`

```rust
use rndr_motion::glam::Vec3;
use rndr_motion::{
    CameraRail, CameraShot, CameraTarget, Ease, ParticleEmitter, ParticleSystem, PostProcess,
    ScalarTrack, Scene3d, SequenceEvent, Sequencer, TRACK_DOF_APERTURE, TRACK_EXPOSURE,
};

fn tick_cinematic_shot(dt: f32) -> (Scene3d, Vec<SequenceEvent>) {
    let rail = CameraRail::new(
        vec![
            Vec3::new(-4.0, 2.0, 6.0),
            Vec3::new(0.0, 2.5, 5.0),
            Vec3::new(4.0, 2.0, 6.0),
        ],
        false,
    );

    let mut seq = Sequencer::new(6.0);
    seq.add_shot(CameraShot {
        name: "hero_dolly".into(),
        start: 0.0,
        end: 6.0,
        rail,
        target: CameraTarget::Fixed(Vec3::ZERO),
        fov_start_deg: 42.0,
        fov_end_deg: 32.0,
        focus_distance: None, // auto-focuses on camera.distance
        ease: Ease::Smooth,
    });

    let mut exposure = ScalarTrack::new(TRACK_EXPOSURE);
    exposure.add_key(0.0, -0.3, Ease::Smooth);
    exposure.add_key(6.0, 0.2, Ease::Smooth);
    seq.add_scalar_track(exposure);

    let mut dof = ScalarTrack::new(TRACK_DOF_APERTURE);
    dof.add_key(0.0, 0.55, Ease::Linear);
    seq.add_scalar_track(dof);

    seq.add_event(SequenceEvent::new(2.0, "ignite", "brazier"));
    seq.play();

    let mut vfx = ParticleSystem::with_emitter(ParticleEmitter::fire(Vec3::ZERO));
    let mut scene = Scene3d {
        post: PostProcess::cinematic(),
        ..Scene3d::default()
    };

    let events = seq.step(dt);
    seq.apply_to_scene(&mut scene);
    vfx.step(dt);
    scene.sparks = vfx.sparks();
    (scene, events)
}
```

### 4.4 Unified `GameWorld` (Rapier Physics + `NavMesh` / `CrowdSim` + `SpatialMixer`)

```rust
use rndr_game::prelude::*;

fn step_world_sim(dt: f32) -> (Scene3d, Vec<f32>) {
    let mut scene = Scene3d::default();
    let mut world = GameWorld::default();

    // 1. Dynamic rigid cube synced directly into Scene3d::cubes (backed by Rapier internally).
    let _crate = world.spawn_rigid_cube(
        &mut scene,
        Cube {
            position: Vec3::new(0.0, 3.0, 0.0),
            ..Cube::default()
        },
        2.0,
    );

    // 2. NavMesh pathfinding + RVO crowd steering.
    let obstacles = [NavObstacle::new(
        Vec3::new(-1.0, 0.0, -1.0),
        Vec3::new(1.0, 2.0, 1.0),
    )];
    world.set_nav_grid([-8.0, -8.0], [8.0, 8.0], 1.0, 0.0, &obstacles);
    world.spawn_agent(
        &mut scene,
        Cube {
            position: Vec3::new(-6.0, 0.5, -6.0),
            ..Cube::default()
        },
        3.5,
        0.4,
        Some(Vec3::new(6.0, 0.0, 6.0)),
    );

    // 3. 3D stereo spatial audio anchored to the scene camera.
    world.set_reverb(ReverbConfig::small_room());
    world.add_sound(SpatialSource::sine_tone(
        440.0,
        1.0,
        48_000,
        Vec3::new(2.0, 1.0, 0.0),
    ));

    world.step(&mut scene, dt);
    let mut stereo_pcm = vec![0.0_f32; 512 * 2];
    world.mix_audio(&mut stereo_pcm);

    (scene, stereo_pcm)
}
```

### 4.5 Running the Interactive Showcase

```bash
cargo run -p rndr_motion --example showcase
```

---

## 5. Verification Commands

Run the following feature-matrix, lint, unit, and GPU pixel verification gates from the workspace root:

```bash
# Formatting & design-token lint
cargo fmt --check
python3 scripts/design-lint.py

# Feature-matrix clippy (strict warnings-as-errors)
cargo clippy -p rndr_motion --no-default-features --all-targets -- -D warnings
cargo clippy -p rndr_motion --all-targets -- -D warnings
cargo clippy -p rndr_motion --all-features --all-targets -- -D warnings
cargo clippy -p rndr_motion_ui --no-default-features --all-targets -- -D warnings
cargo clippy -p rndr_motion_ui --all-targets -- -D warnings
cargo clippy -p rndr_game --all-targets -- -D warnings

# GPU-free unit & doc tests
cargo test -p rndr_motion --no-default-features --lib
cargo test -p rndr_motion --doc

# Full-feature tests & headless GPU pixel regression suite
cargo test -p rndr_motion --all-features
cargo test -p rndr_motion --test viewport_pixels
cargo test -p rndr_motion_ui --all-targets
cargo test -p rndr_game --all-targets
```
