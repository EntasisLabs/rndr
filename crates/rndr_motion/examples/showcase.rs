//! Sunset Sanctuary Courtyard — full-stack UE5-craft showcase for `rndr_motion`.
//!
//! Combines physically based Sky IBL, 4-cascade stabilized CSM shadows, exponential height fog
//! with crepuscular light shafts, procedural/sculpted terrain with wind-animated instanced
//! foliage, screen-space reflections (SSR), horizon-based GTAO, Catmull-Clark sculpted GLB
//! centerpiece, procedural `MaterialGraph` PBR pillars, multi-light local accents (point, spot,
//! and rectangular area lights), Niagara-style fire & spark particles with AgX bloom, a
//! centripetal `CameraRail` sequencer, cinematic post-processing, and diagnostic view modes.
//!
//! Run interactively:
//! `cargo run -p rndr_motion --example showcase`
//!
//! Headless beauty shot & diagnostic buffer export:
//! `cargo run -p rndr_motion --example showcase -- --snap out.png --snap-modes modes_dir`
//!
//! Controls (windowed):
//! - Drag left mouse to orbit, scroll to zoom
//! - `1`–`8`: switch `ViewMode` (Lit, Unlit, Clay, Normals, Material, AO, Cascades, Wireframe)
//! - `G`: cycle `PostProcess` preset (Neutral / Cinematic / Portrait DoF / Vintage)
//! - `R`: toggle Screen-Space Reflections (SSR)
//! - `F`: toggle Volumetric Height Fog & Light Shafts
//! - `Space`: toggle `CameraRail` sequencer playback

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rndr_core::clock::ManualClock;
use rndr_core::{
    set_parent, Absolute, App, Color, EffectSlot, Input, Label, Layout, LogicalSize, PointerButton,
    Schedule, Size, TextEngine, TextStyle, Time, Viewport as WindowArea, WindowConfig, World,
};
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    CameraRail, CameraShot, CameraTarget, Cube, Ease, Face, Floor, Fog, Foliage, LocalLight, Look,
    MaterialGraph, Model, OrbitCamera, PaintCanvas3d, ParticleEmitter, ParticleSystem, PostProcess,
    Project, Scene3d, SculptBrush, SculptBrushKind, SculptMesh, Sequencer, Shape, SharedScene, Sky,
    SkyKind, Terrain, ViewMode, Viewport,
};
use rndr_render::{encode_png, Exporter, GpuEffects, ParleyText};

const WINDOW: (f32, f32) = (1280.0, 720.0);
const VIEWPORT: u64 = 1;
const MAT_TEX_SIZE: u32 = 128;
const SSR_DEFAULT: f32 = 0.85;
const AO_DEFAULT: f32 = 0.75;
const RAIL_DURATION: f32 = 24.0;
const BRAZIER_POS: Vec3 = Vec3::new(2.05, 0.56, -1.25);
const HERO_AIM: Vec3 = Vec3::new(0.0, 1.40, 0.15);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GradePreset {
    Neutral,
    Cinematic,
    PortraitDof,
    Vintage,
}

impl GradePreset {
    fn next(self) -> Self {
        match self {
            Self::Neutral => Self::Cinematic,
            Self::Cinematic => Self::PortraitDof,
            Self::PortraitDof => Self::Vintage,
            Self::Vintage => Self::Neutral,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Neutral => "Neutral",
            Self::Cinematic => "Cinematic",
            Self::PortraitDof => "Portrait DoF",
            Self::Vintage => "Vintage",
        }
    }

    fn post(self, focus_distance: f32) -> PostProcess {
        match self {
            Self::Neutral => PostProcess::neutral(),
            Self::Cinematic => PostProcess::cinematic(),
            Self::PortraitDof => PostProcess::portrait_dof(focus_distance),
            Self::Vintage => PostProcess::vintage(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Drag {
    #[default]
    None,
    Orbit([f32; 2]),
}

struct ShowcaseState {
    scene: SharedScene,
    particles: ParticleSystem,
    sequencer: Sequencer,
    hero_bone_index: usize,
    hero_base_rotation: Quat,
    drag: Drag,
    grade: GradePreset,
    ssr_enabled: bool,
    fog_enabled: bool,
    elapsed: f32,
    last: Duration,
    hud_label: Option<rndr_core::Entity>,
}

fn sunset_fog() -> Fog {
    Fog {
        density: 0.022,
        height_falloff: 0.24,
        base_height: -0.5,
        inscattering: 0.60,
        color: None,
        shafts: 0.50,
    }
}

fn build_terrain() -> Terrain {
    let mut terrain = Terrain {
        size: 72.0,
        resolution: 64,
        height_scale: 7.5,
        seed: 42,
        octaves: 5,
        frequency: 0.055,
        grass_color: Color::rgb(0.20, 0.34, 0.16), // design-lint: Showcase palette colour.
        rock_color: Color::rgb(0.32, 0.28, 0.27),  // design-lint: Showcase palette colour.
        snow_color: Color::rgb(0.95, 0.92, 0.90),  // design-lint: Showcase palette colour.
        snow_height: 5.0,
        rock_slope: 0.26,
        heights: None,
        foliage: Some(Foliage {
            density: 2.2,
            blade_height: 0.42,
            wind_strength: 0.18,
            wind_time: 0.0,
            seed: 1337,
            color_base: Color::rgb(0.13, 0.26, 0.11), // design-lint: Showcase palette colour.
            color_tip: Color::rgb(0.42, 0.56, 0.20),  // design-lint: Showcase palette colour.
        }),
        materials: None,
    };

    // Sculpt the central sanctuary basin flat around the courtyard.
    terrain.sculpt_flatten(0.0, 0.0, 7.5, -0.05, 1.0);
    // Raise dramatic snow-dusted alpine peaks along the distant sunset horizon.
    terrain.sculpt_raise(22.0, 12.0, 15.0, 5.2);
    terrain.sculpt_raise(10.0, 24.0, 14.0, 3.4);
    terrain.sculpt_raise(-14.0, 24.0, 16.0, 6.0);
    terrain.sculpt_raise(-24.0, 12.0, 14.0, 4.8);

    // Shape a clean square recess directly underneath the 9.5×9.5 obsidian slab so no
    // terrain vertices or grass tufts poke through the mirror floor, while keeping the
    // foreground camera approach open and gently framing the courtyard perimeter with grass.
    let res = terrain.resolution as usize;
    let half = terrain.size * 0.5;
    let inv_span = 1.0 / (res - 1) as f32;
    if let Some(heights) = terrain.heights.as_mut() {
        for iz in 0..res {
            let wz = -half + (iz as f32 * inv_span) * terrain.size;
            for ix in 0..res {
                let wx = -half + (ix as f32 * inv_span) * terrain.size;
                let box_dist = (wx.abs() - 4.85).max(wz.abs() - 4.85);
                let h = &mut heights[iz * res + ix];
                if box_dist <= 0.0 {
                    // Under the obsidian slab: depressed below grass blade height.
                    *h = -0.70;
                } else if box_dist < 4.5 {
                    // Smooth landscaped meadow apron right outside the obsidian curb.
                    let t = (box_dist / 4.5).clamp(0.0, 1.0);
                    let smooth = t * t * (3.0 - 2.0 * t);
                    let apron = -0.06 + 0.25 * smooth;
                    *h = apron + (*h - apron) * (smooth * smooth);
                }
                // Keep the foreground approach corridor (-X, -Z) gently open below camera eye.
                if wx < -2.0 && wz < -2.0 {
                    let radial = wx.hypot(wz);
                    if radial < 15.0 {
                        let open = (1.0 - radial / 15.0).clamp(0.0, 1.0);
                        let cap = 0.65 - 0.55 * open;
                        *h = (*h).min(cap);
                    }
                }
            }
        }
    }

    terrain
}

fn build_hero_sculpt() -> Result<(Arc<Model>, Look), Box<dyn Error>> {
    let mut mesh = SculptMesh::subdivided_cube(1.65, 2);

    let wing_draw = SculptBrush {
        kind: SculptBrushKind::Draw,
        extent: 0.72,
        strength: 0.92,
        falloff: 0.75,
        invert: false,
        symmetry_x: true,
    };
    let crown_draw = SculptBrush {
        kind: SculptBrushKind::Draw,
        extent: 0.56,
        strength: 0.95,
        falloff: 0.9,
        invert: false,
        symmetry_x: true,
    };
    let flute_carve = SculptBrush {
        kind: SculptBrushKind::Draw,
        extent: 0.52,
        strength: 0.68,
        falloff: 0.95,
        invert: true,
        symmetry_x: true,
    };
    let waist_pinch = SculptBrush {
        kind: SculptBrushKind::Pinch,
        extent: 0.68,
        strength: 0.72,
        falloff: 0.8,
        invert: false,
        symmetry_x: true,
    };
    let ridge_crease = SculptBrush {
        kind: SculptBrushKind::Crease,
        extent: 0.48,
        strength: 0.55,
        falloff: 1.0,
        invert: false,
        symmetry_x: true,
    };

    mesh.begin_stroke();
    // 1. Pull out dramatic sweeping twin solar wings on the upper left/right shoulders.
    for _ in 0..3 {
        mesh.apply_brush(
            Vec3::new(0.64, 0.34, 0.08),
            Vec3::new(0.86, 0.50, 0.10),
            Vec3::ZERO,
            &wing_draw,
        );
    }
    // 2. Sculpt a soaring twin-crested crown spire at the apex.
    for _ in 0..3 {
        mesh.apply_brush(
            Vec3::new(0.24, 0.74, -0.04),
            Vec3::new(0.22, 0.97, -0.08),
            Vec3::ZERO,
            &crown_draw,
        );
    }
    // 3. Flare the lower chalice base so it anchors solidly onto the brass plinth.
    for _ in 0..2 {
        mesh.apply_brush(
            Vec3::new(0.50, -0.58, 0.25),
            Vec3::new(0.76, -0.35, 0.54),
            Vec3::ZERO,
            &wing_draw,
        );
    }
    // 4. Cinch a graceful hourglass waist between the wings and base.
    for _ in 0..3 {
        mesh.apply_brush(
            Vec3::new(0.52, -0.18, 0.16),
            Vec3::new(0.92, -0.10, 0.36),
            Vec3::ZERO,
            &waist_pinch,
        );
    }
    // 5. Carve concave mirror bowls and crisp sculptural creases to split teal & gold reflections.
    for _ in 0..2 {
        mesh.apply_brush(
            Vec3::new(0.42, 0.08, 0.52),
            Vec3::new(0.55, 0.12, 0.82),
            Vec3::ZERO,
            &flute_carve,
        );
        mesh.apply_brush(
            Vec3::new(0.30, 0.28, -0.50),
            Vec3::new(0.42, 0.24, -0.87),
            Vec3::ZERO,
            &ridge_crease,
        );
    }

    let gold_color = Color::rgb(0.98, 0.79, 0.36); // design-lint: Showcase palette colour.
    let hero_look = Look {
        metallic: 0.94,
        roughness: Some(0.14),
        clearcoat: 0.70,
        shine: 0.94,
        ..Look::default()
    };

    let glb = mesh.to_glb("HeroSculpt", gold_color, hero_look);
    let model = Arc::new(Model::read(glb).map_err(|e| format!("hero GLB load failed: {e}"))?);
    Ok((model, hero_look))
}

fn bake_surface(graph: MaterialGraph) -> Result<Arc<PaintCanvas3d>, Box<dyn Error>> {
    let baked = graph.bake(MAT_TEX_SIZE, MAT_TEX_SIZE)?;
    Ok(Arc::new(PaintCanvas3d::from_baked(&baked)))
}

fn apply_all_visible_faces(cube: &mut Cube, paint: &Arc<PaintCanvas3d>) {
    for face in [Face::Front, Face::Back, Face::Left, Face::Right, Face::Top] {
        cube.surface_paint.insert(face, Arc::clone(paint));
    }
}

fn build_sequencer() -> Sequencer {
    let rail = CameraRail::new(
        vec![
            Vec3::new(-5.7, 2.55, -6.1),
            Vec3::new(0.9, 2.75, -7.8),
            Vec3::new(6.8, 2.55, -3.5),
            Vec3::new(5.8, 3.15, 4.9),
            Vec3::new(-1.5, 2.85, 7.2),
            Vec3::new(-7.1, 2.55, 1.5),
        ],
        true,
    );
    let mut seq = Sequencer::new(RAIL_DURATION);
    seq.looping = true;
    seq.add_shot(CameraShot {
        name: "Sanctuary Orbit".into(),
        start: 0.0,
        end: RAIL_DURATION,
        rail,
        target: CameraTarget::Fixed(HERO_AIM),
        fov_start_deg: 45.5,
        fov_end_deg: 45.5,
        focus_distance: None,
        ease: Ease::Linear,
    });
    seq.seek(0.0);
    seq
}

fn build_particles() -> ParticleSystem {
    let mut system = ParticleSystem::new();

    let mut fire = ParticleEmitter::fire(BRAZIER_POS);
    fire.rate = 66.0;
    fire.max_particles = 300;
    let fire_idx = system.add_emitter(fire);

    let mut sparks = ParticleEmitter::sparks_shower(BRAZIER_POS + Vec3::Y * 0.10);
    sparks.rate = 52.0;
    sparks.speed = [2.4, 5.2];
    sparks.floor_y = Some(0.02);
    let sparks_idx = system.add_emitter(sparks);

    system.burst(fire_idx, 30);
    system.burst(sparks_idx, 26);
    for _ in 0..60 {
        system.step(1.0 / 60.0);
    }
    system
}

fn build_local_lights(elapsed: f32) -> Vec<LocalLight> {
    let flicker = 1.0 + 0.12 * (elapsed * 7.3).sin() + 0.07 * (elapsed * 13.1).cos();
    let brazier_light = LocalLight::point(
        BRAZIER_POS + Vec3::Y * 0.58,
        Color::rgb(1.0, 0.52, 0.14), // design-lint: Showcase palette colour.
        8.6 * flicker,
        11.5,
    );
    let rim_origin = Vec3::new(-2.45, 1.95, 1.05);
    let rim_target = Vec3::new(0.0, 1.02, 0.0);
    let rim_spot = LocalLight::spot(
        rim_origin,
        rim_target - rim_origin,
        Color::rgb(0.08, 0.90, 1.0), // design-lint: Showcase palette colour.
        18.0,
        13.5,
        0.36,
        0.78,
    );
    let overhead_panel = LocalLight::area(
        Vec3::new(0.0, 4.8, -0.4),
        Vec3::X,
        Vec3::Z,
        4.8,
        4.8,
        Color::rgb(1.0, 0.90, 0.78), // design-lint: Showcase palette colour.
        3.0,
        14.5,
    );
    vec![brazier_light, rim_spot, overhead_panel]
}

fn build_scene(
    sequencer: &Sequencer,
    particles: &ParticleSystem,
) -> Result<(Scene3d, usize, Quat), Box<dyn Error>> {
    let (hero_model, hero_look) = build_hero_sculpt()?;

    let mut project = Project::default();
    project
        .add_model(hero_model, "HeroSculpt", Vec3::new(0.0, 0.22, 0.0))
        .map_err(|e| format!("failed to add hero model: {e:?}"))?;

    let mut scene = project.document().scene(0.0, OrbitCamera::default());
    let hero_bone_index = 0usize;
    let hero_base_rotation = Quat::from_rotation_y(0.75);
    if let Some(bone) = scene.cubes.get_mut(hero_bone_index) {
        bone.look = hero_look;
        bone.rotation = hero_base_rotation;
    }

    // Atmosphere, Sky IBL, low golden sunset directional key light, and height fog.
    scene.sky = Some(Sky::new(SkyKind::Sunset));
    scene.light = SkyKind::Sunset.light();
    scene.fog = Some(sunset_fog());
    scene.floor = Floor::None;
    scene.terrain = Some(build_terrain());
    scene.ao_strength = AO_DEFAULT;
    scene.ssr_strength = SSR_DEFAULT;
    scene.exposure = 0.08;
    scene.post = PostProcess::cinematic();
    scene.lights = build_local_lights(0.0);

    // Mirror-glossy obsidian courtyard slab (SSR showcase!).
    let obsidian_color = Color::rgb(0.08, 0.10, 0.14); // design-lint: Showcase palette colour.
    scene.cubes.push(Cube {
        shape: Shape::Cube,
        position: Vec3::new(0.0, -0.04, 0.0),
        scale: Vec3::new(9.5, 0.08, 9.5),
        color: obsidian_color,
        look: Look {
            metallic: 0.15,
            roughness: Some(0.05),
            shine: 0.95,
            clearcoat: 0.45,
            ..Look::default()
        },
        ..Cube::default()
    });

    // Subtle dark architectural perimeter curb framing the mirror slab cleanly against the grass.
    let curb_color = Color::rgb(0.14, 0.14, 0.17); // design-lint: Showcase palette colour.
    let curb_look = Look {
        metallic: 0.35,
        roughness: Some(0.35),
        shine: 0.65,
        ..Look::default()
    };
    for (pos, scale) in [
        (Vec3::new(0.0, 0.03, 4.78), Vec3::new(9.76, 0.14, 0.22)),
        (Vec3::new(0.0, 0.03, -4.78), Vec3::new(9.76, 0.14, 0.22)),
        (Vec3::new(4.78, 0.03, 0.0), Vec3::new(0.22, 0.14, 9.56)),
        (Vec3::new(-4.78, 0.03, 0.0), Vec3::new(0.22, 0.14, 9.56)),
    ] {
        scene.cubes.push(Cube {
            shape: Shape::Cube,
            position: pos,
            scale,
            color: curb_color,
            look: curb_look,
            ..Cube::default()
        });
    }

    // Stepped dark bronze ceremonial dais beneath the sculpted gold centerpiece.
    let dais_color = Color::rgb(0.15, 0.14, 0.17); // design-lint: Showcase palette colour.
    let brass_trim = Color::rgb(0.80, 0.60, 0.28); // design-lint: Showcase palette colour.
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, 0.09, 0.0),
        scale: Vec3::new(2.35, 0.18, 2.35),
        color: dais_color,
        look: Look {
            metallic: 0.35,
            roughness: Some(0.32),
            shine: 0.65,
            ..Look::default()
        },
        ..Cube::default()
    });
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, 0.20, 0.0),
        scale: Vec3::new(1.88, 0.04, 1.88),
        color: brass_trim,
        look: Look {
            metallic: 0.90,
            roughness: Some(0.18),
            shine: 0.88,
            ..Look::default()
        },
        ..Cube::default()
    });

    // Bake all 4 procedural MaterialGraph PBR textures at 128×128.
    let brick_paint = bake_surface(MaterialGraph::brick_wall())?;
    let rusted_paint = bake_surface(MaterialGraph::rusted_iron())?;
    let cobble_paint = bake_surface(MaterialGraph::cobblestone())?;
    let wood_paint = bake_surface(MaterialGraph::wood_planks())?;

    let capstone_color = Color::rgb(0.15, 0.16, 0.20); // design-lint: Showcase palette colour.
    let capstone_look = Look {
        metallic: 0.58,
        roughness: Some(0.24),
        shine: 0.78,
        ..Look::default()
    };

    // Helper to build a single-tier or two-tier architectural pillar with natural ~1:1.25 UV aspect.
    let mut push_pillar =
        |paint: &Arc<PaintCanvas3d>, x: f32, z: f32, width: f32, tier_h: f32, tiers: usize| {
            // Grounded plinth foot resting flush on the obsidian mirror slab.
            let plinth_h = 0.14;
            scene.cubes.push(Cube {
                shape: Shape::Cube,
                position: Vec3::new(x, plinth_h * 0.5, z),
                scale: Vec3::new(width + 0.18, plinth_h, width + 0.18),
                color: capstone_color,
                look: capstone_look,
                ..Cube::default()
            });

            let mut cur_y = plinth_h;
            for tier in 0..tiers {
                let shrink = if tier > 0 { 0.06 } else { 0.0 };
                let w = width - shrink;
                let mut block = Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(x, cur_y + tier_h * 0.5, z),
                    scale: Vec3::new(w, tier_h, w),
                    color: Color::WHITE,
                    look: Look {
                        roughness: Some(0.5),
                        ..Look::default()
                    },
                    ..Cube::default()
                };
                apply_all_visible_faces(&mut block, paint);
                scene.cubes.push(block);
                cur_y += tier_h;

                // Architectural bronze belt course / crown cornice between and atop tiers.
                let cap_h = 0.12;
                scene.cubes.push(Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(x, cur_y + cap_h * 0.5, z),
                    scale: Vec3::new(w + 0.18, cap_h, w + 0.18),
                    color: capstone_color,
                    look: capstone_look,
                    ..Cube::default()
                });
                cur_y += cap_h;
            }
            cur_y
        };

    // 4 flanking procedural MaterialGraph PBR pillars & pedestals on the obsidian stage.
    // Left-front pedestal: weathered rusted iron catching firelight & sunset highlights.
    push_pillar(&rusted_paint, 3.05, -2.65, 1.24, 1.56, 1);
    // Right-front pedestal: carved cobblestone catching cool teal rim spotlight.
    let cobble_top_y = push_pillar(&cobble_paint, -2.95, 2.35, 1.26, 1.48, 1);
    // Left-back two-tier column: terracotta brick slicing across volumetric sun shafts.
    push_pillar(&brick_paint, 3.15, 2.15, 1.22, 1.45, 2);
    // Right-back two-tier column: warm timber planks framing the sunset & mountain valley.
    push_pillar(&wood_paint, -1.05, 3.45, 1.18, 1.38, 2);

    // Fire brazier pedestal & glowing ember bed driving the Niagara-style particle plume.
    let brazier_iron = Color::rgb(0.14, 0.13, 0.15); // design-lint: Showcase palette colour.
    let ember_glow = Color::rgb(1.0, 0.56, 0.14); // design-lint: Showcase palette colour.
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(BRAZIER_POS.x, 0.28, BRAZIER_POS.z),
        scale: Vec3::new(0.78, 0.56, 0.78),
        color: brazier_iron,
        look: Look {
            metallic: 0.84,
            roughness: Some(0.30),
            shine: 0.74,
            ..Look::default()
        },
        ..Cube::default()
    });
    scene.cubes.push(Cube {
        shape: Shape::Sphere,
        position: Vec3::new(BRAZIER_POS.x, 0.54, BRAZIER_POS.z),
        scale: Vec3::new(0.58, 0.18, 0.58),
        color: ember_glow,
        look: Look {
            glow: 1.0,
            roughness: Some(0.45),
            ..Look::default()
        },
        ..Cube::default()
    });

    // Glowing teal sanctuary orb perched atop the cobblestone pedestal, motivating the teal rim spot.
    let teal_beacon = Color::rgb(0.14, 0.90, 1.0); // design-lint: Showcase palette colour.
    scene.cubes.push(Cube {
        shape: Shape::Sphere,
        position: Vec3::new(-2.95, cobble_top_y + 0.18, 2.35),
        scale: Vec3::splat(0.34),
        color: teal_beacon,
        look: Look {
            glow: 0.98,
            metallic: 0.2,
            roughness: Some(0.10),
            shine: 0.92,
            ..Look::default()
        },
        ..Cube::default()
    });

    // Apply initial camera rail pose and populate sparks.
    sequencer.apply_to_scene(&mut scene);
    particles.emit_sparks(&mut scene.sparks);

    Ok((scene, hero_bone_index, hero_base_rotation))
}

fn hud_text(state: &ShowcaseState, mode: ViewMode) -> String {
    format!(
        "Sunset Sanctuary  ·  Mode [1-8]: {}  ·  Grade [G]: {}  ·  SSR [R]: {}  ·  Fog [F]: {}  ·  Rail [Space]: {}",
        mode.name(),
        state.grade.name(),
        if state.ssr_enabled { "On" } else { "Off" },
        if state.fog_enabled { "On" } else { "Off" },
        if state.sequencer.playing { "Playing" } else { "Paused" },
    )
}

fn build(app: &mut App, interactive: bool) -> Result<(), Box<dyn Error>> {
    let mut sequencer = build_sequencer();
    if interactive {
        sequencer.play();
    }
    let particles = build_particles();
    let (built_scene, hero_bone_index, hero_base_rotation) = build_scene(&sequencer, &particles)?;

    let shared = SharedScene::default();
    *shared.lock().unwrap() = built_scene;

    let world = app.world_mut();
    world.insert_resource::<Arc<dyn TextEngine>>(Arc::new(ParleyText::bundled()));
    let mut effects = GpuEffects::new();
    effects.insert(VIEWPORT, Viewport::new(Arc::clone(&shared)));
    world.insert_resource(effects);

    let fill = || Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    };
    let bg_color = Color::rgb(0.05, 0.05, 0.08); // design-lint: Showcase palette colour.
    let root = world.spawn((fill(), bg_color));
    let view = world.spawn((
        fill(),
        Absolute::fill(0.0),
        EffectSlot::new(VIEWPORT).animated(),
    ));
    set_parent(world, view, root);

    let mut state = ShowcaseState {
        scene: shared,
        particles,
        sequencer,
        hero_bone_index,
        hero_base_rotation,
        drag: Drag::None,
        grade: GradePreset::Cinematic,
        ssr_enabled: true,
        fog_enabled: true,
        elapsed: 0.0,
        last: Duration::ZERO,
        hud_label: None,
    };

    if interactive {
        let initial_hud = hud_text(&state, ViewMode::Lit);
        let help = world.spawn((
            Layout::column(),
            Absolute {
                left: Some(20.0),
                bottom: Some(18.0),
                ..Absolute::default()
            },
            Label::new(initial_hud),
            TextStyle {
                size: 13.0,
                ..TextStyle::default()
            },
        ));
        set_parent(world, help, root);
        state.hud_label = Some(help);
    }

    world.insert_resource(state);
    app.add_system(Schedule::Update, step);
    Ok(())
}

fn step(world: &mut World) {
    let input = world.resource::<Input>().cloned().unwrap_or_default();
    let now = world.resource::<Time>().map_or(Duration::ZERO, |t| t.now);

    let Some(state) = world.resource_mut::<ShowcaseState>() else {
        return;
    };

    let dt = now.saturating_sub(state.last).as_secs_f32().min(0.1);
    state.last = now;
    state.elapsed += dt;

    let shared = Arc::clone(&state.scene);
    let mut scene = shared.lock().unwrap();

    // Pointer orbit & zoom (pauses camera rail so user control never fights the rail).
    let pointer = input.pointer;
    if pointer.pressed && pointer.button == PointerButton::Left {
        let start = pointer.press_at.unwrap_or(pointer.position);
        state.drag = Drag::Orbit(start);
        state.sequencer.pause();
    }
    if let Drag::Orbit(last) = state.drag {
        let dx = pointer.position[0] - last[0];
        let dy = pointer.position[1] - last[1];
        scene.camera.orbit(-dx * 0.007, dy * 0.007);
        state.drag = Drag::Orbit(pointer.position);
    }
    if !pointer.down {
        state.drag = Drag::None;
    }
    if input.scroll[1] != 0.0 {
        state.sequencer.pause();
        scene.camera.zoom((-input.scroll[1] * 0.002).exp());
    }

    // Keyboard shortcuts: 1-8 ViewMode, G PostProcess, R SSR, F Fog, Space rail playback.
    for ch in input.chars.chars() {
        match ch {
            '1'..='8' => {
                let idx = (ch as usize) - ('1' as usize);
                scene.view_mode = ViewMode::ALL[idx];
            }
            'g' | 'G' => {
                state.grade = state.grade.next();
            }
            'r' | 'R' => {
                state.ssr_enabled = !state.ssr_enabled;
            }
            'f' | 'F' => {
                state.fog_enabled = !state.fog_enabled;
            }
            ' ' => {
                if state.sequencer.playing {
                    state.sequencer.pause();
                } else {
                    state.sequencer.play();
                }
            }
            _ => {}
        }
    }

    if state.sequencer.playing && dt > 0.0 {
        state.sequencer.step(dt);
        state.sequencer.apply_to_scene(&mut scene);
    } else {
        scene.camera_cut = false;
    }

    // Apply toggled visual settings & live animations.
    scene.ssr_strength = if state.ssr_enabled { SSR_DEFAULT } else { 0.0 };
    scene.fog = state.fog_enabled.then(sunset_fog);
    scene.post = state.grade.post(scene.camera.distance);
    scene.post.grain_time = state.elapsed;

    // Gentle turntable rotation on the sculpted gold centerpiece.
    if let Some(bone) = scene.cubes.get_mut(state.hero_bone_index) {
        bone.rotation = state.hero_base_rotation * Quat::from_rotation_y(state.elapsed * 0.25);
    }

    // Animate wind-swaying terrain foliage, flickering firelight, and Niagara particles.
    if let Some(terrain) = scene.terrain.as_mut() {
        if let Some(foliage) = terrain.foliage.as_mut() {
            foliage.wind_time = state.elapsed;
        }
    }
    scene.lights = build_local_lights(state.elapsed);

    if dt > 0.0 {
        state.particles.step(dt);
    }
    scene.sparks.clear();
    state.particles.emit_sparks(&mut scene.sparks);

    let mode = scene.view_mode;
    drop(scene);

    let hud_entity = state.hud_label;
    let next_hud = hud_entity.map(|_| hud_text(state, mode));
    if let (Some(entity), Some(text)) = (hud_entity, next_hud) {
        if let Some(label) = world.get_mut::<Label>(entity) {
            label.text = text;
        }
    }
}

struct CliOptions {
    snap: Option<String>,
    snap_modes: Option<String>,
}

fn parse_args() -> Result<CliOptions, Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut opts = CliOptions {
        snap: None,
        snap_modes: None,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--snap" => {
                i += 1;
                let path = args.get(i).ok_or("--snap needs a file path")?.clone();
                opts.snap = Some(path);
            }
            "--snap-modes" => {
                i += 1;
                let dir = args
                    .get(i)
                    .ok_or("--snap-modes needs a directory path")?
                    .clone();
                opts.snap_modes = Some(dir);
            }
            other => return Err(format!("unknown option `{other}`").into()),
        }
        i += 1;
    }
    Ok(opts)
}

fn render_png(exporter: &mut Exporter, app: &mut App, out: &Path) -> Result<(), Box<dyn Error>> {
    app.update();
    let painted = rndr_paint::frame(app);
    let image = exporter.render_frame(
        Some(app.world()),
        &painted,
        WINDOW.0 as u32,
        WINDOW.1 as u32,
        1.0,
    )?;
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out, encode_png(&image)?)?;
    Ok(())
}

fn run_headless(opts: &CliOptions) -> Result<(), Box<dyn Error>> {
    let mut app = App::new();
    build(&mut app, false)?;

    let clock = Arc::new(ManualClock::new());
    app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
    app.world_mut()
        .insert_resource(WindowArea::new(WINDOW.0, WINDOW.1));

    // Advance one clean deterministic tick so every resource is primed.
    clock.advance(Duration::from_millis(16));
    app.world_mut().insert_resource(Input::default());
    app.update();

    let mut exporter = Exporter::new()?;
    let shared = app
        .world()
        .resource::<ShowcaseState>()
        .map(|s| Arc::clone(&s.scene))
        .ok_or("missing showcase state")?;

    if let Some(path) = &opts.snap {
        shared.lock().unwrap().view_mode = ViewMode::Lit;
        render_png(&mut exporter, &mut app, Path::new(path))?;
    }

    if let Some(dir) = &opts.snap_modes {
        let dir_path = Path::new(dir);
        std::fs::create_dir_all(dir_path)?;
        for (filename, mode) in [
            ("lit.png", ViewMode::Lit),
            ("clay.png", ViewMode::Clay),
            ("normals.png", ViewMode::Normals),
            ("material.png", ViewMode::Material),
        ] {
            shared.lock().unwrap().view_mode = mode;
            render_png(&mut exporter, &mut app, &dir_path.join(filename))?;
        }
        shared.lock().unwrap().view_mode = ViewMode::Lit;
    }

    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let opts = parse_args()?;
    if opts.snap.is_some() || opts.snap_modes.is_some() {
        return run_headless(&opts);
    }

    let mut app = App::new();
    build(&mut app, true)?;
    app.world_mut().insert_resource(WindowConfig {
        title: "rndr motion · Sunset Sanctuary Showcase".into(),
        size: LogicalSize::new(WINDOW.0, WINDOW.1),
        ..WindowConfig::default()
    });
    rndr_render::run(app);
    Ok(())
}
