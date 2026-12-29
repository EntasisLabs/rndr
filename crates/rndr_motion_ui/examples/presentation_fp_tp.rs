//! "SHRINE COURTYARD — FP/TP PRESENTATION"
//!
//! 1280×720 showcase of First-Person / Over-Shoulder / Third-Person presentation
//! powered by real [`rndr_motion::Play`], [`rndr_motion::PresentationCamera`],
//! [`rndr_motion::StairSlopeSolver`], [`rndr_motion_ui::InputMap`],
//! [`rndr_motion_ui::InputTracker`], and [`rndr_motion_ui::paint_prompt_hud`].
//!
//! # CLI Modes
//!
//! - Export 3 comparison keyframes (`01_presentation_third_person.png`,
//!   `02_presentation_over_shoulder.png`, `03_presentation_first_person.png`):
//!   `cargo run -p rndr_motion_ui --all-features --example presentation_fp_tp -- --keyframes <DIR>`
//! - Interactive 1280×720 window (`WASD` move, `Shift` sprint, `Space` jump,
//!   `V` cycle 3P/OTS/1P, `E` hold interact, drag pointer to look):
//!   `cargo run -p rndr_motion_ui --all-features --example presentation_fp_tp`

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rndr_character::{Build, Cut, Finish, Garment, Hair, Person, Style};
use rndr_core::{
    frame_wake, set_parent, Absolute, App, Color, EffectSlot, Entity, HeldKeys, IgnorePointer,
    Input, KeyCode, Layout, LogicalSize, Rect, Schedule, Size, SurfaceSlot, Time, WindowConfig,
    World,
};
use rndr_motion::glam::{Vec2, Vec3};
use rndr_motion::{
    CameraRelativeLayers, Edit, Floor, Fog, GroundContact, Interactable, Light, LocalLight, Look,
    Object, PerspectiveMode, PerspectivePreset, Play, Project, Property, Shape, SharedScene, Sky,
    SkyKind, StairSlopeSolver, SurfaceProbe, TraversalConfig, Viewport,
};
use rndr_motion_ui::{
    paint_prompt_hud, InputMap, InputTracker, PromptHudModel, ACTION_INTERACT,
    ACTION_TOGGLE_PERSPECTIVE,
};
use rndr_paint::{frame_with_snapshot_frame, Canvas, CanvasPainter, CanvasRegistry};
use rndr_render::sequence::CaptureApp;
use rndr_render::{encode_png, run, Exporter, GpuEffects};
use rndr_ui::{apply_theme_bridge, Appearance, UiTheme};

const STAGE_W: f32 = 1280.0;
const STAGE_H: f32 = 720.0;
const CAPTURE_W: u32 = 1280;
const CAPTURE_H: u32 = 720;
const CAPTURE_SCALE: f32 = 1.0;

const VIEWPORT_EFFECT_ID: u64 = 0x5052_4553_3344; // "PRES3D"
const HUD_SURFACE_SLOT_ID: u64 = 0x5052_4553_4855; // "PRESHU"

/// Shrine gate interaction anchor positioned directly in front of the glowing rune doors.
const SHRINE_GATE_ANCHOR: Vec3 = Vec3::new(0.0, 1.58, 3.00);

/// Courtyard stairs and walkable ramp geometry shared between the 3D scene and `StairSlopeSolver`.
const STAIR_START_Z: f32 = 1.50;
const STAIR_TREAD_DEPTH: f32 = 0.50;
const STAIR_RISER_HEIGHT: f32 = 0.22;
const STAIR_COUNT: usize = 6;
const RAMP_SLOPE_DEG: f32 = 24.0;
const RAMP_START_Z: f32 = 1.50;
const RAMP_LENGTH: f32 = 3.25;

enum RunMode {
    Live,
    Keyframes(PathBuf),
}

/// Shared HUD model resource read every frame by [`PromptHudPainter`].
#[derive(Clone, Debug, Default)]
struct HudState {
    model: PromptHudModel,
}

/// 2D [`CanvasPainter`] bound to the top-level [`SurfaceSlot`] composited above the 3D viewport.
struct PromptHudPainter {
    slot_entity: Entity,
}

impl CanvasPainter for PromptHudPainter {
    fn paint(&self, world: &World, canvas: &mut Canvas) {
        let rect = world
            .get::<Rect>(self.slot_entity)
            .copied()
            .unwrap_or(Rect {
                x: 0.0,
                y: 0.0,
                w: STAGE_W,
                h: STAGE_H,
            });
        let Some(hud) = world.resource::<HudState>() else {
            return;
        };
        paint_prompt_hud(world, canvas, rect, &hud.model);
    }
}

/// Interactive window simulation state stored as a [`World`] resource.
struct LivePresentationState {
    play: Play,
    input_map: InputMap,
    tracker: InputTracker,
    shared_scene: SharedScene,
    last_pointer: Option<[f32; 2]>,
    gate_opened: bool,
}

/// Deterministic surface probe modeling the exact courtyard stone staircase (+X) and
/// 24-degree stone slope ramp (-X) for [`StairSlopeSolver`] verification.
struct CourtyardSurfaceProbe;

impl CourtyardSurfaceProbe {
    fn surface_at(x: f32, z: f32) -> (f32, Vec3) {
        // Stone staircase on screen-left (+X: 2.3..4.3, 6 risers of 0.22m).
        if (2.3..=4.3).contains(&x) && z >= STAIR_START_Z {
            let max_z = STAIR_START_Z + STAIR_COUNT as f32 * STAIR_TREAD_DEPTH;
            if z < max_z {
                let step_idx = ((z - STAIR_START_Z) / STAIR_TREAD_DEPTH).floor() as usize + 1;
                let y = (step_idx.min(STAIR_COUNT) as f32) * STAIR_RISER_HEIGHT;
                return (y, Vec3::Y);
            }
            return (STAIR_COUNT as f32 * STAIR_RISER_HEIGHT, Vec3::Y);
        }
        // Walkable 24-degree slope ramp on screen-right (-X: -4.3..-2.3).
        if (-4.3..=-2.3).contains(&x) && z >= RAMP_START_Z {
            let rad = RAMP_SLOPE_DEG.to_radians();
            let run = RAMP_LENGTH * rad.cos();
            let rise = RAMP_LENGTH * rad.sin();
            if z <= RAMP_START_Z + run {
                let t = (z - RAMP_START_Z) / run;
                let normal = Vec3::new(0.0, rad.cos(), -rad.sin()).normalize();
                return (t * rise, normal);
            }
            return (rise, Vec3::Y);
        }
        (0.0, Vec3::Y)
    }
}

impl SurfaceProbe for CourtyardSurfaceProbe {
    fn probe_ground(&self, origin: Vec3, max_distance: f32) -> Option<GroundContact> {
        let (y, normal) = Self::surface_at(origin.x, origin.z);
        let dist = origin.y - y;
        (dist >= 0.0 && dist <= max_distance).then_some(GroundContact {
            point: Vec3::new(origin.x, y, origin.z),
            normal,
            distance: dist,
        })
    }

    fn probe_blocked(&self, feet: Vec3, _radius: f32, _height: f32) -> bool {
        let (surface_y, normal) = Self::surface_at(feet.x, feet.z);
        // Simulate crisp vertical stair risers blocking horizontal entry at lower Y.
        normal == Vec3::Y && surface_y - feet.y > 0.05
    }
}

fn main() {
    let mode = match parse_args() {
        Ok(Some(mode)) => mode,
        Ok(None) => return,
        Err(err) => {
            eprintln!("error: {err}");
            print_usage();
            std::process::exit(2);
        }
    };

    let result = match mode {
        RunMode::Keyframes(dir) => run_keyframes(&dir),
        RunMode::Live => {
            run_live();
            Ok(())
        }
    };

    if let Err(err) = result {
        eprintln!("presentation_fp_tp failed: {err}");
        std::process::exit(1);
    }
}

fn print_usage() {
    eprintln!(
        "\
SHRINE COURTYARD — FP/TP PRESENTATION showcase

USAGE:
    presentation_fp_tp [OPTIONS]

OPTIONS:
    --keyframes <DIR>   Render 3 comparison PNGs (3P, OTS, 1P) at 1280x720 into <DIR>
    -h, --help          Show this help message

Interactive live window controls (no args):
    WASD                Move
    Shift               Sprint
    Space               Jump
    V                   Cycle camera perspective (3P -> OTS -> 1P)
    E (hold)            Open Shrine Gate
    Pointer drag        Look around"
    );
}

fn parse_args() -> Result<Option<RunMode>, String> {
    let mut args = std::env::args().skip(1);
    let mut keyframes_dir: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--keyframes" => {
                let dir = args
                    .next()
                    .ok_or_else(|| "--keyframes requires a directory path".to_owned())?;
                keyframes_dir = Some(PathBuf::from(dir));
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    Ok(Some(match keyframes_dir {
        Some(dir) => RunMode::Keyframes(dir),
        None => RunMode::Live,
    }))
}

// ============================================================================
// Procedural Hero & 3D Shrine Courtyard Scene
// ============================================================================

fn build_hero_person() -> Person {
    Person {
        build: Build {
            man: 0.65,
            age: 22.0,
            muscle: 0.72,
            weight: 0.42,
            tall: 1.76,
            ideal: 0.86,
            ..Build::default()
        },
        style: Style::Simple,
        skin: Finish::new(0.93, 0.79, 0.71, 0.0, 0.56),
        eyes: Color::rgb(0.14, 0.90, 1.0),
        hair: Some(Hair::Spiky),
        hair_color: Finish::new(0.10, 0.72, 0.98, 0.0, 0.34),
        clothes: vec![
            Garment::new(Cut::Tee, Finish::cloth(0.92, 0.95, 0.99)),
            Garment::new(Cut::Jacket, Finish::leather(0.12, 0.20, 0.46)),
            Garment::new(Cut::Trousers, Finish::cloth(0.15, 0.19, 0.32)),
            Garment::new(Cut::Belt, Finish::leather(0.84, 0.62, 0.22)),
            Garment::new(Cut::Gloves, Finish::leather(0.18, 0.22, 0.34)),
            Garment::new(Cut::Boots, Finish::leather(0.11, 0.12, 0.18)),
        ],
        ..Person::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn add_shape(
    project: &mut Project,
    shape: Shape,
    name: &str,
    color: Color,
    pos: Vec3,
    rot_deg: Vec3,
    scale: Vec3,
    look: Option<Look>,
) -> Result<(), String> {
    let id = project
        .add(Object::new(shape, name, color))
        .map_err(|e| format!("failed to add '{name}': {e}"))?;
    project
        .edit(Edit::Set {
            id,
            property: Property::Position,
            frame: 0,
            value: pos,
        })
        .map_err(|e| format!("failed to position '{name}': {e}"))?;
    if rot_deg != Vec3::ZERO {
        project
            .edit(Edit::Set {
                id,
                property: Property::Rotation,
                frame: 0,
                value: rot_deg,
            })
            .map_err(|e| format!("failed to rotate '{name}': {e}"))?;
    }
    project
        .edit(Edit::Set {
            id,
            property: Property::Scale,
            frame: 0,
            value: scale,
        })
        .map_err(|e| format!("failed to scale '{name}': {e}"))?;
    if let Some(l) = look {
        project
            .edit(Edit::SetLook(id, Some(l)))
            .map_err(|e| format!("failed to style '{name}': {e}"))?;
    }
    Ok(())
}

fn add_box(
    project: &mut Project,
    name: &str,
    color: Color,
    pos: Vec3,
    scale: Vec3,
    look: Option<Look>,
) -> Result<(), String> {
    add_shape(
        project,
        Shape::Cube,
        name,
        color,
        pos,
        Vec3::ZERO,
        scale,
        look,
    )
}

fn add_box_rot(
    project: &mut Project,
    name: &str,
    color: Color,
    pos: Vec3,
    rot_deg: Vec3,
    scale: Vec3,
    look: Option<Look>,
) -> Result<(), String> {
    add_shape(project, Shape::Cube, name, color, pos, rot_deg, scale, look)
}

fn add_cylinder(
    project: &mut Project,
    name: &str,
    color: Color,
    pos: Vec3,
    scale: Vec3,
    look: Option<Look>,
) -> Result<(), String> {
    add_shape(
        project,
        Shape::Cylinder,
        name,
        color,
        pos,
        Vec3::ZERO,
        scale,
        look,
    )
}

/// Builds the complete Shrine Courtyard [`Project`] with hero, crimson/gold Shrine Gate,
/// glowing cyan energy runes, flanking stone staircase & 24-degree ramp, and colonnade pillars.
fn build_shrine_courtyard_project() -> Result<(Project, rndr_motion::ObjectId), String> {
    let mut project = Project::default();
    project
        .edit(Edit::SetFps(60))
        .map_err(|e| format!("SetFps failed: {e}"))?;
    project
        .edit(Edit::SetLastFrame(240))
        .map_err(|e| format!("SetLastFrame failed: {e}"))?;

    // Warm sunset/twilight sky contrasting amber dusk against cyan shrine runes.
    let sky = Sky {
        kind: SkyKind::Sunset,
        top: Color::rgb(0.08, 0.11, 0.27),
        horizon: Color::rgb(0.92, 0.44, 0.24),
        ground: Color::rgb(0.14, 0.12, 0.17),
        fog: 0.16,
    };
    project
        .edit(Edit::SetSky(Some(sky)))
        .map_err(|e| format!("SetSky failed: {e}"))?;

    project
        .edit(Edit::SetFog(Some(Fog {
            density: 0.011,
            height_falloff: 0.26,
            base_height: 0.0,
            inscattering: 0.42,
            color: Some(Color::rgb(0.46, 0.26, 0.34)),
            shafts: 0.0,
        })))
        .map_err(|e| format!("SetFog failed: {e}"))?;

    // Strong low sunset key light casting dramatic long courtyard shadows.
    let sun = Light {
        color: Color::rgb(1.0, 0.85, 0.68),
        intensity: 1.85,
        ambient: 0.34,
        softness: 0.024,
        ..Light::default()
    }
    .at_angles([-48.0, 26.0]);
    project
        .edit(Edit::SetLight(sun))
        .map_err(|e| format!("SetLight failed: {e}"))?;

    // Cyan shrine rune glow + warm amber terrace lanterns + warm back-side hero rim light.
    project
        .edit(Edit::SetLights(vec![
            LocalLight::point(
                Vec3::new(0.0, 1.78, 2.72),
                Color::rgb(0.14, 0.94, 1.0),
                5.6,
                9.5,
            ),
            LocalLight::point(
                Vec3::new(3.35, 2.35, 4.35),
                Color::rgb(1.0, 0.62, 0.22),
                3.6,
                8.0,
            ),
            LocalLight::point(
                Vec3::new(-3.35, 2.35, 4.35),
                Color::rgb(1.0, 0.62, 0.22),
                3.6,
                8.0,
            ),
            LocalLight::point(
                Vec3::new(2.1, 2.1, -1.9),
                Color::rgb(1.0, 0.74, 0.50),
                2.4,
                9.0,
            ),
        ]))
        .map_err(|e| format!("SetLights failed: {e}"))?;

    // Spawn the procedural hero first so Play binds to them cleanly at courtyard center facing +Z.
    let hero_model = Arc::new(
        build_hero_person()
            .model()
            .map_err(|e| format!("failed to build hero Person model: {e}"))?,
    );
    let hero_id = project
        .add_model(hero_model, "Hero", Vec3::ZERO)
        .map_err(|e| format!("failed to add hero model: {e}"))?;

    // Material presets.
    let stone_look = Look {
        shine: 0.22,
        metallic: 0.05,
        roughness: Some(0.62),
        ..Look::default()
    };
    let dark_stone_look = Look {
        shine: 0.28,
        metallic: 0.10,
        roughness: Some(0.48),
        ..Look::default()
    };
    let lacquer_look = Look {
        shine: 0.62,
        metallic: 0.12,
        roughness: Some(0.24),
        clearcoat: 0.65,
        ..Look::default()
    };
    let gold_look = Look {
        shine: 0.80,
        metallic: 0.88,
        roughness: Some(0.22),
        ..Look::default()
    };
    let rune_glow_look = Look {
        glow: 0.92,
        shine: 0.50,
        ..Look::default()
    };
    let lantern_glow_look = Look {
        glow: 0.88,
        shine: 0.35,
        ..Look::default()
    };

    let stone = Color::rgb(0.24, 0.25, 0.31);
    let stone_light = Color::rgb(0.34, 0.34, 0.40);
    let basalt = Color::rgb(0.13, 0.14, 0.19);
    let crimson = Color::rgb(0.72, 0.11, 0.16);
    let gold = Color::rgb(0.92, 0.72, 0.26);
    let cyan_rune = Color::rgb(0.14, 0.95, 1.0);
    let amber_flame = Color::rgb(1.0, 0.68, 0.22);

    // ------------------------------------------------------------------------
    // 1. Courtyard Flagstone Deck & Central Leading Walkway
    // ------------------------------------------------------------------------
    add_box(
        &mut project,
        "CourtyardDeck",
        Color::rgb(0.18, 0.19, 0.25),
        Vec3::new(0.0, -0.12, 1.8),
        Vec3::new(12.0, 0.20, 14.0),
        Some(dark_stone_look),
    )?;
    // Central inlaid stone processional runner leading straight to the Shrine Gate.
    add_box(
        &mut project,
        "CentralWalkway",
        Color::rgb(0.24, 0.25, 0.32),
        Vec3::new(0.0, 0.008, 0.65),
        Vec3::new(2.30, 0.016, 5.40),
        Some(stone_look),
    )?;
    // Brushed gold border inlays flanking the central walkway.
    for (suffix, x) in [("Left", 1.18_f32), ("Right", -1.18_f32)] {
        add_box(
            &mut project,
            &format!("WalkwayGoldTrim{suffix}"),
            gold,
            Vec3::new(x, 0.016, 0.65),
            Vec3::new(0.08, 0.016, 5.40),
            Some(gold_look),
        )?;
        // Glowing cyan rune channel strips leading the eye from hero to the gate.
        add_box(
            &mut project,
            &format!("WalkwayRuneStrip{suffix}"),
            cyan_rune,
            Vec3::new(x * 0.80, 0.020, 1.45),
            Vec3::new(0.045, 0.012, 2.35),
            Some(rune_glow_look),
        )?;
    }

    // ------------------------------------------------------------------------
    // 2. Dramatic Crimson & Gold Shrine Gate with Glowing Cyan Energy Runes
    // ------------------------------------------------------------------------
    let gate_z = 3.50;
    // Two-tier shrine threshold dais (cleanly ahead of hero, below line-of-sight).
    add_box(
        &mut project,
        "GateDaisLower",
        stone_light,
        Vec3::new(0.0, 0.07, gate_z),
        Vec3::new(4.30, 0.14, 1.55),
        Some(stone_look),
    )?;
    add_box(
        &mut project,
        "GateDaisUpper",
        stone,
        Vec3::new(0.0, 0.20, gate_z + 0.08),
        Vec3::new(3.80, 0.12, 1.18),
        Some(stone_look),
    )?;

    // Twin vermilion lacquer Torii columns + basalt bases + brushed gold collars.
    for (suffix, x) in [("Left", 1.68_f32), ("Right", -1.68_f32)] {
        add_box(
            &mut project,
            &format!("ShrinePillarPlinth{suffix}"),
            basalt,
            Vec3::new(x, 0.42, gate_z),
            Vec3::new(0.58, 0.56, 0.58),
            Some(dark_stone_look),
        )?;
        add_cylinder(
            &mut project,
            &format!("ShrinePillar{suffix}"),
            crimson,
            Vec3::new(x, 2.18, gate_z),
            Vec3::new(0.34, 3.60, 0.34),
            Some(lacquer_look),
        )?;
        add_cylinder(
            &mut project,
            &format!("ShrinePillarGoldBase{suffix}"),
            gold,
            Vec3::new(x, 0.74, gate_z),
            Vec3::new(0.39, 0.14, 0.39),
            Some(gold_look),
        )?;
        add_cylinder(
            &mut project,
            &format!("ShrinePillarGoldCap{suffix}"),
            gold,
            Vec3::new(x, 3.62, gate_z),
            Vec3::new(0.40, 0.14, 0.40),
            Some(gold_look),
        )?;
    }

    // Lower tie-beam (Nuki), upper roof lintel (Kasagi), and gold ornament trim.
    add_box(
        &mut project,
        "ShrineNuki",
        crimson,
        Vec3::new(0.0, 3.22, gate_z),
        Vec3::new(4.55, 0.22, 0.28),
        Some(lacquer_look),
    )?;
    add_box(
        &mut project,
        "ShrineNukiGoldBar",
        gold,
        Vec3::new(0.0, 3.35, gate_z - 0.14),
        Vec3::new(4.40, 0.06, 0.05),
        Some(gold_look),
    )?;
    add_box(
        &mut project,
        "ShrineKasagiBeam",
        crimson,
        Vec3::new(0.0, 3.76, gate_z),
        Vec3::new(5.10, 0.22, 0.44),
        Some(lacquer_look),
    )?;
    add_box(
        &mut project,
        "ShrineKasagiCap",
        basalt,
        Vec3::new(0.0, 3.96, gate_z),
        Vec3::new(5.55, 0.20, 0.56),
        Some(lacquer_look),
    )?;
    add_box(
        &mut project,
        "ShrineKasagiGoldTrim",
        gold,
        Vec3::new(0.0, 3.85, gate_z - 0.24),
        Vec3::new(5.25, 0.06, 0.06),
        Some(gold_look),
    )?;
    // Upper shrine plaque medallion glowing cyan between Nuki and Kasagi.
    add_box(
        &mut project,
        "ShrinePlaqueFrame",
        gold,
        Vec3::new(0.0, 3.50, gate_z - 0.12),
        Vec3::new(0.68, 0.48, 0.12),
        Some(gold_look),
    )?;
    add_box(
        &mut project,
        "ShrinePlaqueRune",
        cyan_rune,
        Vec3::new(0.0, 3.50, gate_z - 0.17),
        Vec3::new(0.50, 0.32, 0.06),
        Some(rune_glow_look),
    )?;

    // Carved dark double sanctuary gate doors + gold cross-bands.
    for (suffix, x) in [("Left", 0.72_f32), ("Right", -0.72_f32)] {
        add_box(
            &mut project,
            &format!("ShrineDoorLeaf{suffix}"),
            Color::rgb(0.11, 0.12, 0.18),
            Vec3::new(x, 1.68, gate_z + 0.06),
            Vec3::new(1.36, 2.84, 0.18),
            Some(dark_stone_look),
        )?;
        // Crimson inner frame rail & gold rivet band on each door leaf.
        add_box(
            &mut project,
            &format!("ShrineDoorBandTop{suffix}"),
            gold,
            Vec3::new(x, 2.62, gate_z - 0.04),
            Vec3::new(1.24, 0.09, 0.05),
            Some(gold_look),
        )?;
        add_box(
            &mut project,
            &format!("ShrineDoorBandMid{suffix}"),
            gold,
            Vec3::new(x, 1.68, gate_z - 0.04),
            Vec3::new(1.24, 0.08, 0.05),
            Some(gold_look),
        )?;
        add_box(
            &mut project,
            &format!("ShrineDoorBandBot{suffix}"),
            gold,
            Vec3::new(x, 0.72, gate_z - 0.04),
            Vec3::new(1.24, 0.09, 0.05),
            Some(gold_look),
        )?;
    }

    // Glowing cyan energy runes across the Shrine Gate face (Look { glow: 0.92 }).
    let rune_z = gate_z - 0.06;
    // Vertical central seam conduit.
    add_box(
        &mut project,
        "GateRuneSeamVertical",
        cyan_rune,
        Vec3::new(0.0, 1.68, rune_z),
        Vec3::new(0.08, 2.66, 0.06),
        Some(rune_glow_look),
    )?;
    // Central glowing diamond seal + rotated halo frame right at eye level (y = 1.68).
    add_box_rot(
        &mut project,
        "GateRuneCoreDiamond",
        cyan_rune,
        Vec3::new(0.0, 1.68, rune_z - 0.03),
        Vec3::new(0.0, 0.0, 45.0),
        Vec3::new(0.46, 0.46, 0.07),
        Some(rune_glow_look),
    )?;
    add_box_rot(
        &mut project,
        "GateRuneGoldCollar",
        gold,
        Vec3::new(0.0, 1.68, rune_z - 0.01),
        Vec3::new(0.0, 0.0, 45.0),
        Vec3::new(0.62, 0.62, 0.05),
        Some(gold_look),
    )?;
    // Flanking geometric cyan rune bars on both door leaves.
    for (suffix, x) in [("Left", 0.78_f32), ("Right", -0.78_f32)] {
        add_box(
            &mut project,
            &format!("GateRuneVertOuter{suffix}"),
            cyan_rune,
            Vec3::new(x * 1.45, 1.68, rune_z),
            Vec3::new(0.06, 2.15, 0.05),
            Some(rune_glow_look),
        )?;
        add_box(
            &mut project,
            &format!("GateRuneUpperGlyph{suffix}"),
            cyan_rune,
            Vec3::new(x, 2.22, rune_z),
            Vec3::new(0.54, 0.07, 0.05),
            Some(rune_glow_look),
        )?;
        add_box(
            &mut project,
            &format!("GateRuneLowerGlyph{suffix}"),
            cyan_rune,
            Vec3::new(x, 1.14, rune_z),
            Vec3::new(0.54, 0.07, 0.05),
            Some(rune_glow_look),
        )?;
        add_box_rot(
            &mut project,
            &format!("GateRuneNode{suffix}"),
            cyan_rune,
            Vec3::new(x, 1.68, rune_z - 0.01),
            Vec3::new(0.0, 0.0, 45.0),
            Vec3::new(0.20, 0.20, 0.05),
            Some(rune_glow_look),
        )?;
    }
    // Glowing cyan energy bar tucked under the Nuki tie-beam.
    add_box(
        &mut project,
        "GateRuneLintelBar",
        cyan_rune,
        Vec3::new(0.0, 3.07, gate_z - 0.09),
        Vec3::new(3.02, 0.065, 0.06),
        Some(rune_glow_look),
    )?;

    // ------------------------------------------------------------------------
    // 3. Flanking Stone Staircase (+X, Screen-Left) & Walkable 24-deg Ramp (-X, Screen-Right)
    // ------------------------------------------------------------------------
    let stair_x = 3.30;
    let stair_w = 1.80;
    for step in 1..=STAIR_COUNT {
        let top_y = step as f32 * STAIR_RISER_HEIGHT;
        let z_center = STAIR_START_Z + (step as f32 - 0.5) * STAIR_TREAD_DEPTH;
        add_box(
            &mut project,
            &format!("CourtyardStair_{step}"),
            if step % 2 == 0 { stone_light } else { stone },
            Vec3::new(stair_x, top_y * 0.5, z_center),
            Vec3::new(stair_w, top_y, STAIR_TREAD_DEPTH + 0.02),
            Some(stone_look),
        )?;
        // Subtle gold nosing highlight along each riser edge so every tread reads crisply.
        add_box(
            &mut project,
            &format!("CourtyardStairTrim_{step}"),
            gold,
            Vec3::new(stair_x, top_y - 0.015, z_center - STAIR_TREAD_DEPTH * 0.5),
            Vec3::new(stair_w - 0.08, 0.03, 0.04),
            Some(gold_look),
        )?;
    }
    // Elevated landing terrace behind the stairs.
    let terrace_h = STAIR_COUNT as f32 * STAIR_RISER_HEIGHT;
    add_box(
        &mut project,
        "StairTerraceLeft",
        stone,
        Vec3::new(stair_x, terrace_h * 0.5, 5.25),
        Vec3::new(2.10, terrace_h, 1.55),
        Some(stone_look),
    )?;

    // Walkable 24-degree stone slope ramp on screen-right (-X).
    let ramp_x = -3.30;
    let ramp_w = 1.80;
    let rad = RAMP_SLOPE_DEG.to_radians();
    let ramp_run = RAMP_LENGTH * rad.cos();
    let ramp_rise = RAMP_LENGTH * rad.sin();
    let ramp_thick = 0.24;
    let ramp_top_mid_z = RAMP_START_Z + ramp_run * 0.5;
    let ramp_top_mid_y = ramp_rise * 0.5;
    // Shift slab center along downward surface normal so top plane meets y = 0 at RAMP_START_Z.
    let ramp_center = Vec3::new(
        ramp_x,
        ramp_top_mid_y - ramp_thick * 0.5 * rad.cos(),
        ramp_top_mid_z + ramp_thick * 0.5 * rad.sin(),
    );
    add_box_rot(
        &mut project,
        "CourtyardSlopeRamp",
        stone_light,
        ramp_center,
        Vec3::new(-RAMP_SLOPE_DEG, 0.0, 0.0),
        Vec3::new(ramp_w, ramp_thick, RAMP_LENGTH),
        Some(stone_look),
    )?;
    // Solid support pier strictly beneath the upper end of the ramp (never pokes through slope).
    add_box(
        &mut project,
        "RampSupportUnder",
        basalt,
        Vec3::new(ramp_x, 0.275, RAMP_START_Z + ramp_run * 0.825),
        Vec3::new(ramp_w - 0.12, 0.55, ramp_run * 0.35),
        Some(dark_stone_look),
    )?;
    // Gold edge rails along the walkable ramp showing its 24-degree climb clearly.
    for (suffix, dx) in [("Inner", 0.84_f32), ("Outer", -0.84_f32)] {
        add_box_rot(
            &mut project,
            &format!("RampRail{suffix}"),
            gold,
            Vec3::new(ramp_x + dx, ramp_top_mid_y + 0.03, ramp_top_mid_z),
            Vec3::new(-RAMP_SLOPE_DEG, 0.0, 0.0),
            Vec3::new(0.06, 0.05, RAMP_LENGTH),
            Some(gold_look),
        )?;
    }
    // Matching elevated terrace at the top of the ramp.
    add_box(
        &mut project,
        "RampTerraceRight",
        stone,
        Vec3::new(ramp_x, ramp_rise * 0.5, 5.25),
        Vec3::new(2.10, ramp_rise, 1.55),
        Some(stone_look),
    )?;

    // Flanking stone shrine lanterns perched on both elevated terraces.
    for (suffix, x) in [("Left", stair_x), ("Right", ramp_x)] {
        let base_y = terrace_h;
        add_box(
            &mut project,
            &format!("LanternPedestal{suffix}"),
            basalt,
            Vec3::new(x, base_y + 0.45, 4.70),
            Vec3::new(0.32, 0.90, 0.32),
            Some(dark_stone_look),
        )?;
        add_box(
            &mut project,
            &format!("LanternCore{suffix}"),
            amber_flame,
            Vec3::new(x, base_y + 1.08, 4.70),
            Vec3::new(0.30, 0.34, 0.30),
            Some(lantern_glow_look),
        )?;
        add_box(
            &mut project,
            &format!("LanternCap{suffix}"),
            crimson,
            Vec3::new(x, base_y + 1.36, 4.70),
            Vec3::new(0.56, 0.16, 0.56),
            Some(lacquer_look),
        )?;
    }

    // ------------------------------------------------------------------------
    // 4. Courtyard Stone Colonnade Pillars, Balustrade Walls & Distant Sanctuary
    // ------------------------------------------------------------------------
    let pillar_zs = [-1.4_f32, 1.1, 3.8, 6.2];
    for (side_name, x) in [("Left", 4.65_f32), ("Right", -4.65_f32)] {
        // Continuous low stone balustrade wall along each courtyard flank.
        add_box(
            &mut project,
            &format!("BalustradeWall{side_name}"),
            stone,
            Vec3::new(x, 0.46, 2.40),
            Vec3::new(0.34, 0.92, 9.40),
            Some(stone_look),
        )?;
        add_box(
            &mut project,
            &format!("BalustradeCap{side_name}"),
            basalt,
            Vec3::new(x, 0.96, 2.40),
            Vec3::new(0.46, 0.10, 9.55),
            Some(dark_stone_look),
        )?;
        for (idx, z) in pillar_zs.iter().enumerate() {
            add_box(
                &mut project,
                &format!("ColonnadeBase{side_name}_{idx}"),
                basalt,
                Vec3::new(x, 0.30, *z),
                Vec3::new(0.68, 0.60, 0.68),
                Some(dark_stone_look),
            )?;
            add_box(
                &mut project,
                &format!("ColonnadeShaft{side_name}_{idx}"),
                stone_light,
                Vec3::new(x, 1.95, *z),
                Vec3::new(0.48, 2.90, 0.48),
                Some(stone_look),
            )?;
            add_box(
                &mut project,
                &format!("ColonnadeCapital{side_name}_{idx}"),
                crimson,
                Vec3::new(x, 3.50, *z),
                Vec3::new(0.66, 0.22, 0.66),
                Some(lacquer_look),
            )?;
        }
    }

    // Distant twilight inner sanctuary backdrop wall & tiered roof silhouette behind the gate.
    add_box(
        &mut project,
        "SanctuaryBackWall",
        Color::rgb(0.14, 0.14, 0.21),
        Vec3::new(0.0, 2.30, 8.80),
        Vec3::new(11.6, 4.60, 0.60),
        Some(dark_stone_look),
    )?;
    add_box(
        &mut project,
        "SanctuaryRoofTier1",
        basalt,
        Vec3::new(0.0, 4.85, 8.60),
        Vec3::new(12.6, 0.42, 1.80),
        Some(lacquer_look),
    )?;
    add_box(
        &mut project,
        "SanctuaryTowerBody",
        Color::rgb(0.18, 0.16, 0.24),
        Vec3::new(0.0, 6.20, 9.20),
        Vec3::new(5.40, 2.50, 2.40),
        Some(dark_stone_look),
    )?;
    add_box(
        &mut project,
        "SanctuaryRoofTier2",
        crimson,
        Vec3::new(0.0, 7.60, 9.20),
        Vec3::new(6.80, 0.36, 3.10),
        Some(lacquer_look),
    )?;

    Ok((project, hero_id))
}

/// Creates a configured [`Play`] session with the Shrine Gate [`Interactable`] registered.
fn create_courtyard_play() -> Result<Play, String> {
    let (project, hero_id) = build_shrine_courtyard_project()?;
    let mut play = Play::new(project.document(), Some(hero_id), 0.0)
        .ok_or_else(|| "Play::new returned None for Shrine Courtyard".to_owned())?;
    play.set_traversal_config(TraversalConfig::default());
    play.add_interactable(Interactable {
        id: 1,
        label: "Shrine Gate".to_owned(),
        verb: "Open".to_owned(),
        position: SHRINE_GATE_ANCHOR,
        max_range: 6.5,
        cone_cos: 0.70,
        hold_seconds: 1.0,
        priority: 10,
        enabled: true,
    });
    play.set_perspective(PerspectivePreset::third_person());
    Ok(play)
}

fn perspective_badge_label(mode: PerspectiveMode) -> &'static str {
    match mode {
        PerspectiveMode::ThirdPerson => "3P · THIRD PERSON",
        PerspectiveMode::OverShoulder => "OTS · OVER SHOULDER",
        PerspectiveMode::FirstPerson => "1P · FIRST PERSON",
        PerspectiveMode::FreeOrbit => "FREE ORBIT",
        PerspectiveMode::Cutscene => "CUTSCENE",
    }
}

fn build_hud_model(play: &Play, input_map: &InputMap) -> PromptHudModel {
    let mode = play.perspective().unwrap_or(PerspectiveMode::ThirdPerson);
    let toggle_glyph = input_map.primary_glyph(ACTION_TOGGLE_PERSPECTIVE);
    let interact_glyph = input_map.primary_glyph(ACTION_INTERACT);
    let (verb, label, hold_progress) = match play.interaction_prompt() {
        Some(prompt) => (
            prompt.verb.clone(),
            prompt.label.clone(),
            prompt.hold_progress,
        ),
        None => (String::new(), String::new(), 0.0),
    };
    PromptHudModel {
        key_glyph: interact_glyph,
        verb,
        label,
        hold_progress,
        perspective_label: Some(perspective_badge_label(mode).to_owned()),
        toggle_key_glyph: Some(toggle_glyph),
    }
}

fn sync_scene_from_play(play: &Play, shared_scene: &SharedScene) {
    let mut scene = play.scene();
    scene.floor = Floor::Plain;
    *shared_scene.lock().unwrap_or_else(|e| e.into_inner()) = scene;
}

/// Mounts the compositing stack into `world`:
/// Root `Layout::fill()` container with 2 `Absolute::fill(0.0)` children:
/// 1. `EffectSlot` hosting `rndr_motion::Viewport` fed by `play.scene()`
/// 2. `SurfaceSlot` painted by [`PromptHudPainter`] calling `paint_prompt_hud`.
fn mount_compositing_stack(world: &mut World, shared_scene: SharedScene) {
    apply_theme_bridge(
        world,
        UiTheme {
            appearance: Appearance::Dark,
            ..UiTheme::default()
        },
    );

    if world.resource::<GpuEffects>().is_none() {
        world.insert_resource(GpuEffects::new());
    }
    if let Some(effects) = world.resource_mut::<GpuEffects>() {
        effects.insert(VIEWPORT_EFFECT_ID, Viewport::new(shared_scene));
    }

    let fill = Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    };

    let root = world.spawn((fill,));
    let viewport_entity = world.spawn((
        fill,
        Absolute::fill(0.0),
        IgnorePointer,
        EffectSlot::new(VIEWPORT_EFFECT_ID),
    ));
    let hud_entity = world.spawn((
        fill,
        Absolute::fill(0.0),
        IgnorePointer,
        SurfaceSlot {
            id: HUD_SURFACE_SLOT_ID,
        },
    ));
    set_parent(world, viewport_entity, root);
    set_parent(world, hud_entity, root);

    if world.resource::<CanvasRegistry>().is_none() {
        world.insert_resource(CanvasRegistry::new());
    }
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        registry.insert(
            HUD_SURFACE_SLOT_ID,
            PromptHudPainter {
                slot_entity: hud_entity,
            },
        );
    }
    world.insert_resource(HudState::default());
}

/// Runs [`StairSlopeSolver`] against the courtyard staircase (+X) and 24-degree ramp (-X)
/// and prints a 1-line verification summary with `stepped_up`, `slope_angle_deg`, and `camera_layers`.
fn verify_courtyard_traversal(layers: CameraRelativeLayers) {
    let solver = StairSlopeSolver::new(TraversalConfig::default());
    let probe = CourtyardSurfaceProbe;
    let dt = 1.0 / 60.0;

    // Step across the first courtyard stone riser on +X (0.22m rise).
    let stair_res = solver.solve_step_with_probe(
        Vec3::new(3.30, 0.0, STAIR_START_Z - 0.08),
        Vec3::new(0.0, 0.0, 0.18),
        0.0,
        true,
        dt,
        &probe,
    );

    // Traverse up the 24-degree stone slope ramp on -X.
    let ramp_start_z = RAMP_START_Z + 0.45;
    let (ramp_y, _) = CourtyardSurfaceProbe::surface_at(-3.30, ramp_start_z);
    let ramp_res = solver.solve_step_with_probe(
        Vec3::new(-3.30, ramp_y, ramp_start_z),
        Vec3::new(0.0, 0.0, 0.15),
        0.0,
        true,
        dt,
        &probe,
    );

    println!(
        "verification: stepped_up={:.3}m (on_ground={}) | slope_angle_deg={:.1}deg (on_ground={}, steep={}) | camera_layers=(fp={:.2}, tp={:.2}, hide_head={}, aim_pitch={:.3})",
        stair_res.stepped_up,
        stair_res.on_ground,
        ramp_res.slope_angle_deg,
        ramp_res.on_ground,
        ramp_res.on_steep_slope,
        layers.fp_viewmodel_weight,
        layers.tp_fullbody_weight,
        layers.hide_head_bone,
        layers.upper_body_aim_pitch,
    );
}

// ============================================================================
// Headless Keyframe Capture Mode (`--keyframes <dir>`)
// ============================================================================

/// Steps `play` through the real `InputMap -> InputTracker -> Play::step_presentation` pipeline.
fn step_with_input(
    play: &mut Play,
    input_map: &InputMap,
    tracker: &mut InputTracker,
    held_keys: &[KeyCode],
    mouse_delta_px: Vec2,
    dt: f32,
) {
    let frame = tracker.update_raw(
        input_map,
        held_keys,
        &[],
        &[],
        Vec2::ZERO,
        Vec2::ZERO,
        mouse_delta_px,
        dt,
    );
    if frame.just_pressed(ACTION_TOGGLE_PERSPECTIVE) {
        play.cycle_perspective();
    }
    play.step_presentation(
        Duration::from_secs_f32(dt),
        frame.to_controls(),
        frame.look_delta,
        frame.just_pressed(ACTION_INTERACT),
        frame.is_held(ACTION_INTERACT),
    );
}

/// Adjusts camera pitch smoothly via `mouse_delta_px` through `InputTracker` to reach `target_pitch`.
fn aim_pitch_via_input(
    play: &mut Play,
    input_map: &InputMap,
    tracker: &mut InputTracker,
    target_pitch: f32,
    dt: f32,
) {
    let current_pitch = play.camera().pitch;
    let delta_pitch = target_pitch - current_pitch;
    let mouse_y_px = delta_pitch / input_map.look.mouse_sensitivity;
    step_with_input(
        play,
        input_map,
        tracker,
        &[],
        Vec2::new(0.0, mouse_y_px),
        dt,
    );
}

fn render_current_frame(
    capture: &mut CaptureApp,
    exporter: &mut Exporter,
    play: &Play,
    input_map: &InputMap,
    shared_scene: &SharedScene,
    target_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    sync_scene_from_play(play, shared_scene);
    let hud_model = build_hud_model(play, input_map);
    capture
        .app
        .world_mut()
        .insert_resource(HudState { model: hud_model });

    let (_, rendered) = frame_with_snapshot_frame(&mut capture.app, |world, painted| {
        exporter.render_frame(Some(world), painted, CAPTURE_W, CAPTURE_H, CAPTURE_SCALE)
    });
    let image = rendered?;
    let png = encode_png(&image)?;
    fs::write(target_path, png)?;
    Ok(())
}

fn run_keyframes(out_dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(out_dir)?;

    let mut play = create_courtyard_play()?;
    let input_map = InputMap::first_person();
    let mut tracker = InputTracker::new();
    let shared_scene = SharedScene::default();

    let mut capture = CaptureApp::new(CAPTURE_W, CAPTURE_H, CAPTURE_SCALE)?;
    mount_compositing_stack(capture.app.world_mut(), Arc::clone(&shared_scene));
    let mut exporter = Exporter::new()?;

    let dt = 1.0 / 60.0;

    // ------------------------------------------------------------------------
    // Frame 1: 3P · THIRD PERSON — full hero in front of glowing Shrine Gate & stairs
    // ------------------------------------------------------------------------
    aim_pitch_via_input(&mut play, &input_map, &mut tracker, 0.21, dt);
    for _ in 0..45 {
        step_with_input(&mut play, &input_map, &mut tracker, &[], Vec2::ZERO, dt);
    }
    let tp_prompt = play
        .interaction_prompt()
        .ok_or("expected Shrine Gate prompt in ThirdPerson")?;
    let tp_path = out_dir.join("01_presentation_third_person.png");
    render_current_frame(
        &mut capture,
        &mut exporter,
        &play,
        &input_map,
        &shared_scene,
        &tp_path,
    )?;
    println!(
        "wrote {} (mode={:?}, prompt='[{}] {} {}', hold={:.2}, hide_head={})",
        tp_path.display(),
        play.perspective(),
        input_map.primary_glyph(ACTION_INTERACT),
        tp_prompt.verb,
        tp_prompt.label,
        tp_prompt.hold_progress,
        play.camera_rig_output().is_some_and(|o| o.hide_local_head),
    );

    // ------------------------------------------------------------------------
    // Frame 2: OTS · OVER SHOULDER — press [V] to cycle to OTS, hold [E] ~65%
    // ------------------------------------------------------------------------
    step_with_input(
        &mut play,
        &input_map,
        &mut tracker,
        &[KeyCode::Letter('v')],
        Vec2::ZERO,
        dt,
    );
    // Settle OTS transition cleanly and frame slightly more level toward the rune core.
    for _ in 0..80 {
        step_with_input(&mut play, &input_map, &mut tracker, &[], Vec2::ZERO, dt);
    }
    aim_pitch_via_input(&mut play, &input_map, &mut tracker, 0.03, dt);
    // Hold [E] for 39 ticks (~0.65s of 1.0s hold_seconds) so the HUD renders the active fill bar.
    for _ in 0..39 {
        step_with_input(
            &mut play,
            &input_map,
            &mut tracker,
            &[KeyCode::Letter('e')],
            Vec2::ZERO,
            dt,
        );
    }
    let ots_prompt = play
        .interaction_prompt()
        .ok_or("expected Shrine Gate prompt in OverShoulder")?;
    let ots_path = out_dir.join("02_presentation_over_shoulder.png");
    render_current_frame(
        &mut capture,
        &mut exporter,
        &play,
        &input_map,
        &shared_scene,
        &ots_path,
    )?;
    println!(
        "wrote {} (mode={:?}, prompt='[{}] {} {}', hold={:.2}, hide_head={})",
        ots_path.display(),
        play.perspective(),
        input_map.primary_glyph(ACTION_INTERACT),
        ots_prompt.verb,
        ots_prompt.label,
        ots_prompt.hold_progress,
        play.camera_rig_output().is_some_and(|o| o.hide_local_head),
    );

    // ------------------------------------------------------------------------
    // Frame 3: 1P · FIRST PERSON — release [E], press [V] to cycle to FirstPerson
    // ------------------------------------------------------------------------
    step_with_input(&mut play, &input_map, &mut tracker, &[], Vec2::ZERO, dt);
    step_with_input(
        &mut play,
        &input_map,
        &mut tracker,
        &[KeyCode::Letter('v')],
        Vec2::ZERO,
        dt,
    );
    // Settle smooth 1P transition until fp_weight == 1.0 and hide_local_head == true.
    for _ in 0..90 {
        step_with_input(&mut play, &input_map, &mut tracker, &[], Vec2::ZERO, dt);
    }
    aim_pitch_via_input(&mut play, &input_map, &mut tracker, -0.02, dt);
    step_with_input(&mut play, &input_map, &mut tracker, &[], Vec2::ZERO, dt);

    let fp_out = play
        .camera_rig_output()
        .ok_or("expected CameraRigOutput in FirstPerson")?;
    if !fp_out.hide_local_head {
        return Err("expected hide_local_head == true in FirstPerson".into());
    }
    let fp_prompt = play
        .interaction_prompt()
        .ok_or("expected Shrine Gate prompt in FirstPerson")?;
    let fp_path = out_dir.join("03_presentation_first_person.png");
    render_current_frame(
        &mut capture,
        &mut exporter,
        &play,
        &input_map,
        &shared_scene,
        &fp_path,
    )?;
    println!(
        "wrote {} (mode={:?}, prompt='[{}] {} {}', hold={:.2}, hide_head={})",
        fp_path.display(),
        play.perspective(),
        input_map.primary_glyph(ACTION_INTERACT),
        fp_prompt.verb,
        fp_prompt.label,
        fp_prompt.hold_progress,
        fp_out.hide_local_head,
    );

    verify_courtyard_traversal(play.camera_relative_layers());
    Ok(())
}

// ============================================================================
// Live Interactive Window Mode (No args)
// ============================================================================

struct LivePresentationSlot(Option<LivePresentationState>);

fn run_live() {
    let play = create_courtyard_play().expect("failed to build Shrine Courtyard play session");
    let shared_scene = SharedScene::default();
    let input_map = InputMap::first_person();
    sync_scene_from_play(&play, &shared_scene);
    verify_courtyard_traversal(play.camera_relative_layers());

    let mut app = App::new();
    app.world_mut().insert_resource(WindowConfig {
        title: "SHRINE COURTYARD — FP/TP PRESENTATION".into(),
        size: LogicalSize::new(STAGE_W, STAGE_H),
        ..WindowConfig::default()
    });
    app.world_mut().insert_resource(HeldKeys::default());
    mount_compositing_stack(app.world_mut(), Arc::clone(&shared_scene));
    app.world_mut().insert_resource(HudState {
        model: build_hud_model(&play, &input_map),
    });
    app.world_mut()
        .insert_resource(LivePresentationSlot(Some(LivePresentationState {
            play,
            input_map,
            tracker: InputTracker::new(),
            shared_scene,
            last_pointer: None,
            gate_opened: false,
        })));
    app.add_system(Schedule::Update, step_live_presentation);
    eprintln!(
        "SHRINE COURTYARD live controls: [WASD] move | [Shift] sprint | [Space] jump | [V] cycle 3P/OTS/1P | [E] hold interact | drag mouse to look"
    );
    run(app);
}

fn step_live_presentation(world: &mut World) {
    let dt = world
        .resource::<Time>()
        .map_or(1.0 / 60.0, |t| t.delta.as_secs_f32())
        .clamp(1.0 / 240.0, 0.05);

    let (pointer_pos, pointer_down) = world
        .resource::<Input>()
        .map_or(([0.0; 2], false), |i| (i.pointer.position, i.pointer.down));

    let Some(mut state) = world
        .resource_mut::<LivePresentationSlot>()
        .and_then(|slot| slot.0.take())
    else {
        return;
    };

    let mouse_delta = if pointer_down {
        let delta = state.last_pointer.map_or(Vec2::ZERO, |prev| {
            Vec2::new(pointer_pos[0] - prev[0], pointer_pos[1] - prev[1])
        });
        state.last_pointer = Some(pointer_pos);
        delta
    } else {
        state.last_pointer = None;
        Vec2::ZERO
    };

    let frame = state
        .tracker
        .sample_world(&state.input_map, world, mouse_delta, dt);

    if frame.just_pressed(ACTION_TOGGLE_PERSPECTIVE) {
        let next = state.play.cycle_perspective();
        eprintln!("perspective -> {:?}", next);
    }

    state.play.step_presentation(
        Duration::from_secs_f32(dt),
        frame.to_controls(),
        frame.look_delta,
        frame.just_pressed(ACTION_INTERACT),
        frame.is_held(ACTION_INTERACT),
    );

    if let Some(prompt) = state.play.interaction_prompt() {
        if prompt.triggered && !state.gate_opened {
            state.gate_opened = true;
            eprintln!(
                "interacted: {} {} (target_id={})",
                prompt.verb, prompt.label, prompt.target_id
            );
        }
    }

    sync_scene_from_play(&state.play, &state.shared_scene);
    let hud_model = build_hud_model(&state.play, &state.input_map);
    world.insert_resource(HudState { model: hud_model });
    if let Some(slot) = world.resource_mut::<LivePresentationSlot>() {
        slot.0 = Some(state);
    }
    frame_wake(world);
}
