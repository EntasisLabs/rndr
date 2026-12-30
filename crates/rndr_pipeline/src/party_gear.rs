//! Articulated, naturally posed medieval CRPG party heroes and coastal raiders
//! with layered cloaks, shoulder mantles, sculpted armor, pouches, and class
//! weapons/shields.
//!
//! Every character built by [`mount_geared_character`] consists of 26–32 sculpted
//! articulated primitives mounted into [`Scene3d::cubes`] in a genuine weight-shifted
//! [`CharacterStance`] (contrapposto idle, ascending stair stride, combat crouch, or
//! nautical dock guard) and can be repositioned live via [`reposition_geared_character`].

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

use glam::{EulerRot, Quat, Vec3};
use rndr_core::Color;
use rndr_motion::{Cube, Look, Scene3d, Shape};
use serde::{Deserialize, Serialize};

/// Class and visual silhouette archetype for a geared medieval CRPG character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HeroArchetype {
    /// Heavy plate/brigandine knight with steel longsword, heater shield, and crimson cloak.
    Knight,
    /// Woodland scout with recurve longbow, fletched back quiver, hood, and leather gear.
    Ranger,
    /// Arcane caster with indigo robes, sapphire mantle, oak staff with glowing crystal orb, and satchel.
    Mage,
    /// Agile shadow skirmisher with dual curved daggers, hooded scarf, and dark boiled leather.
    Rogue,
    /// Sea-weathered coastal raider with curved cutlass, round buckler, and crimson raider sash.
    CoastalRaider,
}

impl HeroArchetype {
    /// Every supported [`HeroArchetype`] variant in canonical order.
    pub const ALL: [Self; 5] = [
        Self::Knight,
        Self::Ranger,
        Self::Mage,
        Self::Rogue,
        Self::CoastalRaider,
    ];
}

/// Natural full-body pose and weight distribution for a mounted CRPG character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CharacterStance {
    /// Weight-shifted contrapposto stance with subtle torso twist and relaxed weapon ready.
    NaturalIdle,
    /// Active ascending stride with raised bent lead knee, trailing push-off boot, and forward lean.
    StairClimb,
    /// Lowered athletic combat crouch with braced knees, angled torso, and raised weapon/shield guard.
    CombatReady,
    /// Wide stable nautical watch stance braced on timber planks with open shoulders.
    DockGuard,
}

impl CharacterStance {
    /// Every supported [`CharacterStance`] variant in canonical order.
    pub const ALL: [Self; 4] = [
        Self::NaturalIdle,
        Self::StairClimb,
        Self::CombatReady,
        Self::DockGuard,
    ];
}

/// Declarative spawn specification for mounting a posed, geared CRPG character.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GearedCharacterSpec {
    /// Human-readable hero or NPC name.
    pub name: String,
    /// Class archetype governing armor palette, cloak, headgear, and weapons.
    pub archetype: HeroArchetype,
    /// Natural non-A-pose stance governing joint offsets and limb angles.
    pub stance: CharacterStance,
    /// Grounded world-space foot anchor `(x, ground_y, z)`.
    pub position: Vec3,
    /// Facing yaw angle in radians around `+Y` (`0.0` faces `+Z`).
    pub yaw: f32,
    /// Uniform character scale multiplier (`1.0` = ~1.72m medieval human hero).
    pub scale: f32,
}

impl GearedCharacterSpec {
    /// Creates a [`GearedCharacterSpec`] at `position` with default `scale = 1.0`.
    pub fn new(
        name: impl Into<String>,
        archetype: HeroArchetype,
        stance: CharacterStance,
        position: Vec3,
        yaw: f32,
    ) -> Self {
        Self {
            name: name.into(),
            archetype,
            stance,
            position,
            yaw,
            scale: 1.0,
        }
    }
}

/// Handle to a mounted multi-part character inside [`Scene3d::cubes`], retaining
/// each part's local offset and Euler orientation `(yaw, pitch, roll)` in `YXZ` order
/// so the character can be moved and turned smoothly across frames.
#[derive(Clone, Debug, PartialEq)]
pub struct MountedCharacterRig {
    /// Indices into [`Scene3d::cubes`] belonging to this character.
    pub parts: Vec<usize>,
    /// Per-part `(cube_index, scaled_local_offset, local_euler_yxz)` records.
    pub base_offsets: Vec<(usize, Vec3, Vec3)>,
}

impl MountedCharacterRig {
    /// Number of articulated primitives mounted for this character.
    pub fn part_count(&self) -> usize {
        self.parts.len()
    }

    /// Repositions and reorients every articulated part of this character to `position` and `yaw`.
    pub fn reposition(&self, scene: &mut Scene3d, position: Vec3, yaw: f32) {
        reposition_geared_character(self, scene, position, yaw);
    }
}

// ---------------------------------------------------------------------------
// Material & Palette Helpers
// ---------------------------------------------------------------------------

#[inline]
fn char_rgb(r: f32, g: f32, b: f32) -> Color {
    Color::rgb(r, g, b) // design-lint: World-space 3D character gear & skin PBR albedo.
}

/// Warm organic skin shading calibrated with soft dielectric sheen for exposed face, neck, and hands.
#[inline]
fn skin_look() -> Look {
    Look {
        roughness: Some(0.56),
        shine: 0.22,
        clearcoat: 0.14,
        metallic: 0.0,
        ..Look::default()
    }
}

/// Woven medieval wool/linen cloth shading with subtle grazing velvet sheen on cloaks and mantles.
#[inline]
fn cloth_sheen_look(roughness: f32) -> Look {
    Look {
        roughness: Some(roughness.clamp(0.76, 0.94)),
        shine: 0.14,
        clearcoat: 0.09,
        metallic: 0.0,
        ..Look::default()
    }
}

/// Boiled/oiled adventuring leather shading for boots, belts, pouches, bracers, and satchels.
#[inline]
fn leather_look(roughness: f32) -> Look {
    Look {
        roughness: Some(roughness.clamp(0.58, 0.82)),
        shine: 0.24,
        clearcoat: 0.06,
        metallic: 0.06,
        ..Look::default()
    }
}

/// Forged steel, iron, or burnished brass armor and weapon metal shading.
#[inline]
fn metal_gear_look(metallic: f32, roughness: f32) -> Look {
    Look {
        metallic: metallic.clamp(0.45, 0.96),
        roughness: Some(roughness.clamp(0.16, 0.48)),
        shine: 0.68,
        clearcoat: 0.16,
        ..Look::default()
    }
}

/// Hardwood haft, recurve bow stave, or gnarled staff oak shading.
#[inline]
fn hardwood_look() -> Look {
    Look {
        roughness: Some(0.76),
        shine: 0.16,
        ..Look::default()
    }
}

struct ArchetypePalette {
    tunic: Color,
    armor: Color,
    armor_metallic: bool,
    cloak_outer: Color,
    cloak_inner: Color,
    leather: Color,
    trim_brass: Color,
    headgear: Color,
    headgear_metallic: bool,
    skin: Color,
    steel: Color,
    wood: Color,
}

fn palette_for(archetype: HeroArchetype) -> ArchetypePalette {
    let steel = char_rgb(0.76, 0.78, 0.82);
    let wood = char_rgb(0.36, 0.24, 0.14);
    match archetype {
        HeroArchetype::Knight => ArchetypePalette {
            tunic: char_rgb(0.24, 0.26, 0.30),
            armor: char_rgb(0.64, 0.67, 0.72),
            armor_metallic: true,
            cloak_outer: char_rgb(0.54, 0.14, 0.13),
            cloak_inner: char_rgb(0.40, 0.11, 0.10),
            leather: char_rgb(0.25, 0.17, 0.11),
            trim_brass: char_rgb(0.78, 0.62, 0.26),
            headgear: char_rgb(0.66, 0.69, 0.74),
            headgear_metallic: true,
            skin: char_rgb(0.84, 0.66, 0.52),
            steel,
            wood,
        },
        HeroArchetype::Ranger => ArchetypePalette {
            tunic: char_rgb(0.22, 0.34, 0.20),
            armor: char_rgb(0.36, 0.25, 0.16),
            armor_metallic: false,
            cloak_outer: char_rgb(0.17, 0.30, 0.16),
            cloak_inner: char_rgb(0.23, 0.36, 0.20),
            leather: char_rgb(0.30, 0.20, 0.12),
            trim_brass: char_rgb(0.68, 0.54, 0.26),
            headgear: char_rgb(0.16, 0.28, 0.15),
            headgear_metallic: false,
            skin: char_rgb(0.80, 0.62, 0.48),
            steel,
            wood,
        },
        HeroArchetype::Mage => ArchetypePalette {
            tunic: char_rgb(0.24, 0.18, 0.44),
            armor: char_rgb(0.34, 0.25, 0.54),
            armor_metallic: false,
            cloak_outer: char_rgb(0.16, 0.28, 0.52),
            cloak_inner: char_rgb(0.22, 0.36, 0.60),
            leather: char_rgb(0.28, 0.19, 0.13),
            trim_brass: char_rgb(0.86, 0.70, 0.30),
            headgear: char_rgb(0.22, 0.16, 0.40),
            headgear_metallic: false,
            skin: char_rgb(0.86, 0.70, 0.58),
            steel,
            wood,
        },
        HeroArchetype::Rogue => ArchetypePalette {
            tunic: char_rgb(0.19, 0.20, 0.23),
            armor: char_rgb(0.25, 0.20, 0.18),
            armor_metallic: false,
            cloak_outer: char_rgb(0.15, 0.16, 0.19),
            cloak_inner: char_rgb(0.26, 0.15, 0.15),
            leather: char_rgb(0.21, 0.15, 0.11),
            trim_brass: char_rgb(0.62, 0.52, 0.34),
            headgear: char_rgb(0.14, 0.15, 0.18),
            headgear_metallic: false,
            skin: char_rgb(0.79, 0.61, 0.48),
            steel,
            wood,
        },
        HeroArchetype::CoastalRaider => ArchetypePalette {
            tunic: char_rgb(0.28, 0.24, 0.20),
            armor: char_rgb(0.34, 0.26, 0.20),
            armor_metallic: false,
            cloak_outer: char_rgb(0.58, 0.16, 0.14),
            cloak_inner: char_rgb(0.42, 0.13, 0.12),
            leather: char_rgb(0.24, 0.17, 0.12),
            trim_brass: char_rgb(0.74, 0.56, 0.24),
            headgear: char_rgb(0.60, 0.16, 0.14),
            headgear_metallic: false,
            skin: char_rgb(0.74, 0.54, 0.40),
            steel,
            wood,
        },
    }
}

// ---------------------------------------------------------------------------
// Stance Articulation Solver
// ---------------------------------------------------------------------------

struct StancePose {
    hip_shift: Vec3,
    torso_euler: Vec3, // (yaw, pitch, roll) in YXZ
    head_euler: Vec3,
    // Left / right foot planted positions & yaw/pitch
    l_foot: Vec3,
    l_foot_euler: Vec3,
    r_foot: Vec3,
    r_foot_euler: Vec3,
    // Knee bend forward offsets
    l_knee_fwd: f32,
    r_knee_fwd: f32,
    // Upper arm & forearm Euler angles (YXZ)
    l_upper_arm_euler: Vec3,
    l_forearm_euler: Vec3,
    r_upper_arm_euler: Vec3,
    r_forearm_euler: Vec3,
    // Cloak sweep flare
    cloak_pitch: f32,
    cloak_sway_yaw: f32,
}

fn solve_stance_pose(stance: CharacterStance) -> StancePose {
    match stance {
        CharacterStance::NaturalIdle => StancePose {
            hip_shift: Vec3::new(-0.025, 0.0, 0.0),
            torso_euler: Vec3::new(0.11, 0.04, -0.035),
            head_euler: Vec3::new(-0.15, 0.04, 0.02),
            l_foot: Vec3::new(-0.14, 0.0, -0.04),
            l_foot_euler: Vec3::new(-0.14, 0.0, 0.0),
            r_foot: Vec3::new(0.15, 0.0, 0.10),
            r_foot_euler: Vec3::new(0.20, 0.0, 0.0),
            l_knee_fwd: 0.04,
            r_knee_fwd: 0.07,
            l_upper_arm_euler: Vec3::new(0.08, -0.18, 0.16),
            l_forearm_euler: Vec3::new(0.16, -0.58, 0.08),
            r_upper_arm_euler: Vec3::new(-0.08, -0.24, -0.15),
            r_forearm_euler: Vec3::new(-0.14, -0.66, -0.06),
            cloak_pitch: 0.16,
            cloak_sway_yaw: 0.06,
        },
        CharacterStance::StairClimb => StancePose {
            hip_shift: Vec3::new(-0.01, -0.04, 0.05),
            torso_euler: Vec3::new(0.09, 0.22, -0.04),
            head_euler: Vec3::new(-0.06, -0.12, 0.0),
            l_foot: Vec3::new(-0.13, 0.17, 0.24),
            l_foot_euler: Vec3::new(-0.04, -0.06, 0.0),
            r_foot: Vec3::new(0.13, 0.0, -0.20),
            r_foot_euler: Vec3::new(0.05, 0.20, 0.0),
            l_knee_fwd: 0.19,
            r_knee_fwd: 0.05,
            l_upper_arm_euler: Vec3::new(0.05, 0.26, 0.18),
            l_forearm_euler: Vec3::new(0.10, -0.45, 0.08),
            r_upper_arm_euler: Vec3::new(-0.06, -0.42, -0.16),
            r_forearm_euler: Vec3::new(-0.12, -0.92, -0.06),
            cloak_pitch: 0.34,
            cloak_sway_yaw: -0.05,
        },
        CharacterStance::CombatReady => StancePose {
            hip_shift: Vec3::new(0.015, -0.13, 0.02),
            torso_euler: Vec3::new(-0.28, 0.18, 0.05),
            head_euler: Vec3::new(0.24, -0.08, -0.03),
            l_foot: Vec3::new(-0.20, 0.0, 0.18),
            l_foot_euler: Vec3::new(-0.18, 0.0, 0.0),
            r_foot: Vec3::new(0.21, 0.0, -0.17),
            r_foot_euler: Vec3::new(0.32, 0.0, 0.0),
            l_knee_fwd: 0.16,
            r_knee_fwd: 0.14,
            l_upper_arm_euler: Vec3::new(0.28, -0.68, 0.30),
            l_forearm_euler: Vec3::new(0.38, -1.08, 0.12),
            r_upper_arm_euler: Vec3::new(-0.24, -0.52, -0.34),
            r_forearm_euler: Vec3::new(-0.22, -1.14, -0.14),
            cloak_pitch: 0.30,
            cloak_sway_yaw: 0.14,
        },
        CharacterStance::DockGuard => StancePose {
            hip_shift: Vec3::new(0.02, -0.02, -0.01),
            torso_euler: Vec3::new(0.20, -0.04, 0.03),
            head_euler: Vec3::new(-0.24, 0.02, -0.02),
            l_foot: Vec3::new(-0.18, 0.0, 0.12),
            l_foot_euler: Vec3::new(-0.22, 0.0, 0.0),
            r_foot: Vec3::new(0.18, 0.0, -0.09),
            r_foot_euler: Vec3::new(0.26, 0.0, 0.0),
            l_knee_fwd: 0.06,
            r_knee_fwd: 0.05,
            l_upper_arm_euler: Vec3::new(0.12, -0.26, 0.20),
            l_forearm_euler: Vec3::new(0.24, -0.78, 0.10),
            r_upper_arm_euler: Vec3::new(-0.10, -0.14, -0.18),
            r_forearm_euler: Vec3::new(-0.16, -0.54, -0.08),
            cloak_pitch: 0.20,
            cloak_sway_yaw: -0.11,
        },
    }
}

/// Computes `(center, euler_yxz, length)` for a limb segment spanning `start -> end`.
fn limb_segment_frame(start: Vec3, end: Vec3) -> (Vec3, Vec3, f32) {
    let delta = end - start;
    let len = delta.length().max(0.04);
    let mid = (start + end) * 0.5;
    let dir = delta / len;
    let rot = Quat::from_rotation_arc(Vec3::Y, dir);
    let (y, x, z) = rot.to_euler(EulerRot::YXZ);
    (mid, Vec3::new(y, x, z), len)
}

// ---------------------------------------------------------------------------
// Public Mounting & Repositioning API
// ---------------------------------------------------------------------------

/// Mounts a fully posed, geared medieval CRPG character (26–32 sculpted articulated parts)
/// into `scene.cubes`, grounded cleanly at `spec.position.y` and facing `spec.yaw`.
pub fn mount_geared_character(
    spec: &GearedCharacterSpec,
    scene: &mut Scene3d,
) -> MountedCharacterRig {
    let scale = if spec.scale.is_finite() {
        spec.scale.clamp(0.35, 3.0)
    } else {
        1.0
    };
    let pal = palette_for(spec.archetype);
    let pose = solve_stance_pose(spec.stance);
    let armor_look = if pal.armor_metallic {
        metal_gear_look(0.84, 0.28)
    } else {
        leather_look(0.66)
    };
    let headgear_look = if pal.headgear_metallic {
        metal_gear_look(0.86, 0.26)
    } else {
        cloth_sheen_look(0.86)
    };
    let cloak_look = cloth_sheen_look(0.88);
    let tunic_look = cloth_sheen_look(0.82);
    let brass_look = metal_gear_look(0.88, 0.24);
    let blade_look = metal_gear_look(0.92, 0.18);
    let boot_look = leather_look(0.64);
    let strap_look = leather_look(0.70);

    let mut parts = Vec::with_capacity(32);
    let mut base_offsets = Vec::with_capacity(32);

    let mut add = |shape: Shape,
                   local_pos: Vec3,
                   local_euler_yxz: Vec3,
                   local_scale: Vec3,
                   color: Color,
                   look: Look| {
        let idx = scene.cubes.len();
        let scaled_pos = local_pos * scale;
        scene.cubes.push(Cube {
            shape,
            position: scaled_pos,
            rotation: Quat::from_euler(
                EulerRot::YXZ,
                local_euler_yxz.x,
                local_euler_yxz.y,
                local_euler_yxz.z,
            ),
            scale: (local_scale * scale).max(Vec3::splat(0.01)),
            color,
            look,
            ..Cube::default()
        });
        parts.push(idx);
        base_offsets.push((idx, scaled_pos, local_euler_yxz));
    };

    // Core anatomical landmarks in character-local coordinates (feet grounded at y = 0.0).
    let pelvis = Vec3::new(0.0, 0.84, 0.0) + pose.hip_shift;
    let torso_q = Quat::from_euler(
        EulerRot::YXZ,
        pose.torso_euler.x,
        pose.torso_euler.y,
        pose.torso_euler.z,
    );
    let chest = pelvis + torso_q * Vec3::new(0.0, 0.34, 0.01);
    let neck_base = pelvis + torso_q * Vec3::new(0.0, 0.56, 0.02);
    let head_center = neck_base + Vec3::new(0.0, 0.15, 0.01);

    // 1. Feet, cuffed leather boots & articulated greaves/thighs (8 parts).
    let boot_h = 0.14_f32;
    let legs = [
        (
            -1.0_f32,
            pose.l_foot,
            pose.l_foot_euler,
            pose.l_knee_fwd,
            pelvis + Vec3::new(-0.11, -0.04, 0.0),
        ),
        (
            1.0_f32,
            pose.r_foot,
            pose.r_foot_euler,
            pose.r_knee_fwd,
            pelvis + Vec3::new(0.11, -0.04, 0.0),
        ),
    ];
    for (_side, foot_ground, foot_euler, knee_fwd, hip_joint) in legs {
        // Planted leather boot foot (bottom of boot sits strictly at foot_ground.y >= 0.0).
        add(
            Shape::Cube,
            foot_ground + Vec3::new(0.0, boot_h * 0.5, 0.04),
            foot_euler,
            Vec3::new(0.14, boot_h, 0.25),
            pal.leather,
            boot_look,
        );
        let ankle = foot_ground + Vec3::new(0.0, boot_h * 0.85, 0.0);
        let knee = Vec3::new(
            (hip_joint.x + ankle.x) * 0.5,
            (hip_joint.y + ankle.y) * 0.50 + 0.03,
            (hip_joint.z + ankle.z) * 0.5 + knee_fwd,
        );
        // Cuffed boot greave / shin.
        let (shin_c, shin_e, shin_len) = limb_segment_frame(ankle, knee);
        add(
            Shape::Cylinder,
            shin_c,
            shin_e,
            Vec3::new(0.155, shin_len * 1.10, 0.155),
            if pal.armor_metallic {
                pal.armor
            } else {
                pal.leather
            },
            if pal.armor_metallic {
                armor_look
            } else {
                boot_look
            },
        );
        // Thigh / armored cuisse.
        let (thigh_c, thigh_e, thigh_len) = limb_segment_frame(knee, hip_joint);
        add(
            Shape::Cylinder,
            thigh_c,
            thigh_e,
            Vec3::new(0.175, thigh_len * 1.08, 0.175),
            pal.tunic,
            tunic_look,
        );
    }

    // 2. Leather sword-belt, brass buckle & strapped hip pouches (4 parts).
    add(
        Shape::Cube,
        pelvis + torso_q * Vec3::new(0.0, 0.05, 0.0),
        pose.torso_euler,
        Vec3::new(0.46, 0.095, 0.30),
        pal.leather,
        strap_look,
    );
    add(
        Shape::Cube,
        pelvis + torso_q * Vec3::new(0.0, 0.05, 0.165),
        pose.torso_euler,
        Vec3::new(0.11, 0.095, 0.04),
        pal.trim_brass,
        brass_look,
    );
    // Two strapped hip leather pouches / belt satchel.
    add(
        Shape::Cube,
        pelvis + torso_q * Vec3::new(-0.24, 0.0, 0.05),
        pose.torso_euler + Vec3::new(0.0, 0.0, 0.14),
        Vec3::new(0.11, 0.15, 0.12),
        pal.leather,
        strap_look,
    );
    add(
        Shape::Cube,
        pelvis + torso_q * Vec3::new(0.24, -0.01, -0.03),
        pose.torso_euler + Vec3::new(0.0, 0.0, -0.12),
        Vec3::new(0.10, 0.14, 0.11),
        pal.leather,
        strap_look,
    );

    // 3. Sculpted tunic/tasset waist, upper chestplate & diagonal baldric sash (3 parts).
    add(
        Shape::Cube,
        pelvis + torso_q * Vec3::new(0.0, 0.16, 0.0),
        pose.torso_euler,
        Vec3::new(0.42, 0.42, 0.27),
        pal.tunic,
        tunic_look,
    );
    add(
        Shape::Cube,
        chest + torso_q * Vec3::new(0.0, 0.05, 0.01),
        pose.torso_euler,
        Vec3::new(0.47, 0.34, 0.30),
        pal.armor,
        armor_look,
    );
    // Diagonal baldric / adventurer sash across chest.
    add(
        Shape::Cube,
        chest + torso_q * Vec3::new(0.0, 0.04, 0.155),
        pose.torso_euler + Vec3::new(0.0, 0.0, 0.56),
        Vec3::new(0.085, 0.52, 0.035),
        if matches!(spec.archetype, HeroArchetype::CoastalRaider) {
            pal.cloak_outer
        } else {
            pal.leather
        },
        if matches!(spec.archetype, HeroArchetype::CoastalRaider) {
            cloak_look
        } else {
            strap_look
        },
    );

    // 4. Heavy weathered draped cloak & layered shoulder mantle (4 parts).
    let mantle_pos = pelvis + torso_q * Vec3::new(0.0, 0.51, -0.04);
    add(
        Shape::Cube,
        mantle_pos,
        pose.torso_euler + Vec3::new(0.0, 0.06, 0.0),
        Vec3::new(0.62, 0.14, 0.36),
        pal.cloak_outer,
        cloak_look,
    );
    // Three tapered overlapping cloak cape panels catching directional rim light.
    let cloak_tiers = [
        (
            0.32_f32,
            -0.19_f32,
            0.52_f32,
            0.38_f32,
            0.0_f32,
            pal.cloak_outer,
        ),
        (
            0.02_f32,
            -0.25_f32,
            0.58_f32,
            0.42_f32,
            0.06_f32,
            pal.cloak_inner,
        ),
        (
            -0.28_f32,
            -0.32_f32,
            0.64_f32,
            0.38_f32,
            0.12_f32,
            pal.cloak_outer,
        ),
    ];
    for (cy, cz, cw, ch, flare, col) in cloak_tiers {
        let local_cape = Vec3::new(0.0, cy, cz);
        add(
            Shape::Cube,
            pelvis + torso_q * local_cape,
            Vec3::new(
                pose.torso_euler.x + pose.cloak_sway_yaw,
                pose.torso_euler.y + pose.cloak_pitch + flare,
                pose.torso_euler.z * 0.5,
            ),
            Vec3::new(cw, ch, 0.055),
            col,
            cloak_look,
        );
    }

    // 5. Sculpted pauldrons, articulated upper arms, bracers/forearms & hands (8 parts).
    let l_shoulder = pelvis + torso_q * Vec3::new(-0.30, 0.46, 0.0);
    let r_shoulder = pelvis + torso_q * Vec3::new(0.30, 0.46, 0.0);

    let l_ua_rot = torso_q
        * Quat::from_euler(
            EulerRot::YXZ,
            pose.l_upper_arm_euler.x,
            pose.l_upper_arm_euler.y,
            pose.l_upper_arm_euler.z,
        );
    let r_ua_rot = torso_q
        * Quat::from_euler(
            EulerRot::YXZ,
            pose.r_upper_arm_euler.x,
            pose.r_upper_arm_euler.y,
            pose.r_upper_arm_euler.z,
        );
    let l_elbow = l_shoulder + l_ua_rot * Vec3::new(0.0, -0.29, 0.0);
    let r_elbow = r_shoulder + r_ua_rot * Vec3::new(0.0, -0.29, 0.0);

    let l_fa_rot = torso_q
        * Quat::from_euler(
            EulerRot::YXZ,
            pose.l_forearm_euler.x,
            pose.l_forearm_euler.y,
            pose.l_forearm_euler.z,
        );
    let r_fa_rot = torso_q
        * Quat::from_euler(
            EulerRot::YXZ,
            pose.r_forearm_euler.x,
            pose.r_forearm_euler.y,
            pose.r_forearm_euler.z,
        );
    let l_hand = l_elbow + l_fa_rot * Vec3::new(0.0, -0.27, 0.0);
    let r_hand = r_elbow + r_fa_rot * Vec3::new(0.0, -0.27, 0.0);

    let arms = [
        (l_shoulder, l_elbow, l_hand, -1.0_f32),
        (r_shoulder, r_elbow, r_hand, 1.0_f32),
    ];
    for (shoulder, elbow, hand, side) in arms {
        // Sculpted layered pauldron over shoulder joint.
        add(
            Shape::Sphere,
            shoulder + Vec3::new(side * 0.02, 0.03, 0.0),
            pose.torso_euler + Vec3::new(0.0, 0.0, -side * 0.20),
            Vec3::new(0.24, 0.19, 0.25),
            pal.armor,
            armor_look,
        );
        // Upper arm sleeve.
        let (ua_c, ua_e, ua_len) = limb_segment_frame(shoulder, elbow);
        add(
            Shape::Cylinder,
            ua_c,
            ua_e,
            Vec3::new(0.135, ua_len * 1.05, 0.135),
            pal.tunic,
            tunic_look,
        );
        // Armored bracer / vambrace forearm.
        let (fa_c, fa_e, fa_len) = limb_segment_frame(elbow, hand);
        add(
            Shape::Cylinder,
            fa_c,
            fa_e,
            Vec3::new(0.125, fa_len * 1.02, 0.125),
            if pal.armor_metallic {
                pal.armor
            } else {
                pal.leather
            },
            if pal.armor_metallic {
                armor_look
            } else {
                strap_look
            },
        );
        // Exposed warm-skinned hand (or steel gauntlet on Knight).
        let is_gauntlet = matches!(spec.archetype, HeroArchetype::Knight);
        add(
            Shape::Sphere,
            hand,
            fa_e,
            Vec3::new(0.105, 0.105, 0.115),
            if is_gauntlet { pal.armor } else { pal.skin },
            if is_gauntlet { armor_look } else { skin_look() },
        );
    }

    // 6. Exposed skin neck, head & archetype headgear (3 parts).
    let head_euler = pose.torso_euler * 0.4 + pose.head_euler;
    add(
        Shape::Cylinder,
        neck_base + Vec3::new(0.0, 0.04, 0.0),
        head_euler,
        Vec3::new(0.13, 0.12, 0.13),
        pal.skin,
        skin_look(),
    );
    add(
        Shape::Sphere,
        head_center,
        head_euler,
        Vec3::new(0.24, 0.27, 0.25),
        pal.skin,
        skin_look(),
    );
    add(
        Shape::Sphere,
        head_center + Vec3::new(0.0, 0.07, -0.02),
        head_euler,
        Vec3::new(0.29, 0.23, 0.30),
        pal.headgear,
        headgear_look,
    );

    // 7. Archetype-specific weapons, shields, quivers, and signature gear (4 parts each -> 31–32 total!).
    let r_weap_euler = Vec3::new(
        pose.torso_euler.x + pose.r_forearm_euler.x * 0.5,
        pose.r_forearm_euler.y + 1.25,
        pose.r_forearm_euler.z * 0.5,
    );
    let r_weap_q = Quat::from_euler(
        EulerRot::YXZ,
        r_weap_euler.x,
        r_weap_euler.y,
        r_weap_euler.z,
    );

    let l_weap_euler = Vec3::new(
        pose.torso_euler.x - 0.32,
        pose.l_forearm_euler.y * 0.35,
        pose.l_forearm_euler.z * 0.4,
    );
    let l_weap_q = Quat::from_euler(
        EulerRot::YXZ,
        l_weap_euler.x,
        l_weap_euler.y,
        l_weap_euler.z,
    );

    match spec.archetype {
        HeroArchetype::Knight => {
            // Forged steel longsword (blade + brass crossguard) in right hand.
            add(
                Shape::Cube,
                r_hand + r_weap_q * Vec3::new(0.0, 0.44, 0.0),
                r_weap_euler,
                Vec3::new(0.045, 0.92, 0.095),
                pal.steel,
                blade_look,
            );
            add(
                Shape::Cube,
                r_hand + r_weap_q * Vec3::new(0.0, 0.06, 0.0),
                r_weap_euler,
                Vec3::new(0.26, 0.045, 0.065),
                pal.trim_brass,
                brass_look,
            );
            // Heater / kite shield with central heraldic brass emblem on left forearm.
            add(
                Shape::Cube,
                l_hand + l_weap_q * Vec3::new(-0.07, 0.05, 0.08),
                l_weap_euler,
                Vec3::new(0.075, 0.68, 0.46),
                pal.armor,
                metal_gear_look(0.76, 0.30),
            );
            add(
                Shape::Cube,
                l_hand + l_weap_q * Vec3::new(-0.115, 0.08, 0.08),
                l_weap_euler,
                Vec3::new(0.03, 0.38, 0.24),
                pal.cloak_outer,
                cloth_sheen_look(0.84),
            );
        }
        HeroArchetype::Ranger => {
            // Recurve longbow (upper & lower bent hardwood limbs) in left hand.
            let bow_base = l_hand + l_weap_q * Vec3::new(-0.04, 0.04, 0.10);
            add(
                Shape::Cube,
                bow_base + l_weap_q * Vec3::new(0.0, 0.30, -0.04),
                l_weap_euler + Vec3::new(0.0, 0.28, 0.06),
                Vec3::new(0.045, 0.62, 0.065),
                pal.wood,
                hardwood_look(),
            );
            add(
                Shape::Cube,
                bow_base + l_weap_q * Vec3::new(0.0, -0.30, -0.04),
                l_weap_euler + Vec3::new(0.0, -0.28, 0.06),
                Vec3::new(0.045, 0.62, 0.065),
                pal.wood,
                hardwood_look(),
            );
            // Back leather arrow quiver + fletched arrow cluster peeking over right shoulder.
            let quiver_pos = pelvis + torso_q * Vec3::new(0.15, 0.38, -0.24);
            add(
                Shape::Cylinder,
                quiver_pos,
                pose.torso_euler + Vec3::new(0.0, 0.14, -0.32),
                Vec3::new(0.13, 0.56, 0.13),
                pal.leather,
                strap_look,
            );
            add(
                Shape::Cylinder,
                quiver_pos + torso_q * Vec3::new(0.10, 0.28, -0.03),
                pose.torso_euler + Vec3::new(0.0, 0.14, -0.32),
                Vec3::new(0.11, 0.18, 0.11),
                char_rgb(0.84, 0.80, 0.72),
                cloth_sheen_look(0.85),
            );
        }
        HeroArchetype::Mage => {
            // Gnarled oak staff held upright/angled in right hand + brass cradle + glowing crystal orb.
            let staff_euler = Vec3::new(pose.torso_euler.x, 0.14, -0.06);
            let staff_q =
                Quat::from_euler(EulerRot::YXZ, staff_euler.x, staff_euler.y, staff_euler.z);
            let staff_mid = Vec3::new(r_hand.x + 0.05, 0.94, r_hand.z + 0.06);
            add(
                Shape::Cylinder,
                staff_mid,
                staff_euler,
                Vec3::new(0.06, 1.84, 0.06),
                pal.wood,
                hardwood_look(),
            );
            let orb_pos = staff_mid + staff_q * Vec3::new(0.0, 0.96, 0.0);
            add(
                Shape::Cylinder,
                orb_pos - staff_q * Vec3::new(0.0, 0.09, 0.0),
                staff_euler,
                Vec3::new(0.15, 0.08, 0.15),
                pal.trim_brass,
                brass_look,
            );
            add(
                Shape::Sphere,
                orb_pos,
                Vec3::ZERO,
                Vec3::new(0.19, 0.21, 0.19),
                char_rgb(1.0, 0.72, 0.22),
                Look {
                    glow: 0.96,
                    roughness: Some(0.14),
                    clearcoat: 0.85,
                    shine: 0.80,
                    ..Look::default()
                },
            );
            // Cross-body leather spell satchel on left hip.
            add(
                Shape::Cube,
                pelvis + torso_q * Vec3::new(-0.27, -0.06, -0.04),
                pose.torso_euler + Vec3::new(0.0, 0.0, 0.18),
                Vec3::new(0.14, 0.22, 0.22),
                pal.leather,
                strap_look,
            );
        }
        HeroArchetype::Rogue => {
            // Dual curved steel daggers (right hand forward strike, left hand reverse guard).
            add(
                Shape::Cube,
                r_hand + r_weap_q * Vec3::new(0.0, 0.24, 0.0),
                r_weap_euler + Vec3::new(0.0, 0.18, 0.08),
                Vec3::new(0.036, 0.48, 0.068),
                pal.steel,
                blade_look,
            );
            add(
                Shape::Cube,
                l_hand + l_weap_q * Vec3::new(0.0, -0.22, 0.06),
                l_weap_euler + Vec3::new(0.15, -0.45, -0.14),
                Vec3::new(0.036, 0.46, 0.068),
                pal.steel,
                blade_look,
            );
            // High wrapped hooded rogue neck scarf + trailing scarf tail.
            add(
                Shape::Cylinder,
                neck_base + Vec3::new(0.0, 0.06, 0.02),
                head_euler,
                Vec3::new(0.27, 0.13, 0.28),
                pal.cloak_inner,
                cloak_look,
            );
            add(
                Shape::Cube,
                pelvis + torso_q * Vec3::new(-0.14, 0.36, -0.22),
                pose.torso_euler + Vec3::new(0.15, 0.28, -0.14),
                Vec3::new(0.14, 0.42, 0.045),
                pal.cloak_inner,
                cloak_look,
            );
        }
        HeroArchetype::CoastalRaider => {
            // Curved naval cutlass + brass basket handguard in right hand.
            add(
                Shape::Cube,
                r_hand + r_weap_q * Vec3::new(0.0, 0.38, 0.02),
                r_weap_euler + Vec3::new(-0.10, 0.12, 0.14),
                Vec3::new(0.045, 0.80, 0.105),
                pal.steel,
                blade_look,
            );
            add(
                Shape::Sphere,
                r_hand + r_weap_q * Vec3::new(0.0, 0.05, 0.03),
                r_weap_euler,
                Vec3::new(0.13, 0.12, 0.14),
                pal.trim_brass,
                brass_look,
            );
            // Iron-bossed wooden round buckler on left arm.
            add(
                Shape::Cylinder,
                l_hand + l_weap_q * Vec3::new(-0.08, 0.04, 0.07),
                l_weap_euler + Vec3::new(0.0, 0.0, FRAC_PI_2),
                Vec3::new(0.42, 0.07, 0.42),
                pal.wood,
                hardwood_look(),
            );
            // Flowing crimson raider waist sash tail hanging off the hip.
            add(
                Shape::Cube,
                pelvis + torso_q * Vec3::new(0.24, -0.16, 0.06),
                pose.torso_euler + Vec3::new(0.10, 0.12, -FRAC_PI_4 * 0.35),
                Vec3::new(0.12, 0.42, 0.055),
                pal.cloak_outer,
                cloak_look,
            );
        }
    }

    let rig = MountedCharacterRig {
        parts,
        base_offsets,
    };
    reposition_geared_character(&rig, scene, spec.position, spec.yaw);
    rig
}

/// Moves and rotates an already-mounted [`MountedCharacterRig`] to a new world
/// `position` and `yaw` (radians around `+Y`), updating every part in `scene.cubes`.
pub fn reposition_geared_character(
    rig: &MountedCharacterRig,
    scene: &mut Scene3d,
    position: Vec3,
    yaw: f32,
) {
    let facing = Quat::from_rotation_y(yaw);
    for &(cube_idx, local_offset, local_euler) in &rig.base_offsets {
        if let Some(cube) = scene.cubes.get_mut(cube_idx) {
            let local_rot =
                Quat::from_euler(EulerRot::YXZ, local_euler.x, local_euler.y, local_euler.z);
            cube.position = position + facing * local_offset;
            cube.rotation = (facing * local_rot).normalize();
        }
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_archetype_and_stance_mounts_cleanly_and_stays_grounded() {
        for archetype in HeroArchetype::ALL {
            for stance in CharacterStance::ALL {
                let mut scene = Scene3d::default();
                let anchor = Vec3::new(4.5, 2.25, -3.0);
                let spec = GearedCharacterSpec::new(
                    format!("{archetype:?}_{stance:?}"),
                    archetype,
                    stance,
                    anchor,
                    0.75,
                );
                let rig = mount_geared_character(&spec, &mut scene);

                assert!(
                    (24..=32).contains(&rig.part_count()),
                    "{archetype:?}/{stance:?}: expected 24..=32 sculpted parts, got {}",
                    rig.part_count()
                );
                assert_eq!(rig.parts.len(), rig.base_offsets.len());
                assert_eq!(rig.parts.len(), scene.cubes.len());

                // Verify lowest boot sole sits grounded near spec.position.y.
                let min_bottom_y = rig
                    .parts
                    .iter()
                    .map(|&idx| {
                        let c = &scene.cubes[idx];
                        c.position.y - c.scale.y * 0.5
                    })
                    .fold(f32::INFINITY, f32::min);
                assert!(
                    (min_bottom_y - anchor.y).abs() < 0.08,
                    "{archetype:?}/{stance:?}: expected grounded bottom near {}, got {min_bottom_y}",
                    anchor.y
                );

                // Verify material diversity: skin/cloth/leather + metallic accents present.
                let has_metal = rig
                    .parts
                    .iter()
                    .any(|&idx| scene.cubes[idx].look.metallic >= 0.70);
                let has_cloth = rig.parts.iter().any(|&idx| {
                    let l = scene.cubes[idx].look;
                    l.metallic == 0.0
                        && l.roughness.is_some_and(|r| r >= 0.80)
                        && l.clearcoat > 0.05
                });
                let has_skin = rig.parts.iter().any(|&idx| {
                    let l = scene.cubes[idx].look;
                    l.metallic == 0.0
                        && l.roughness.is_some_and(|r| (r - 0.56).abs() < 0.02)
                        && l.clearcoat >= 0.12
                });
                assert!(has_metal, "{archetype:?}: expected metallic gear/weapons");
                assert!(has_cloth, "{archetype:?}: expected cloth-sheen cloak/tunic");
                assert!(
                    has_skin,
                    "{archetype:?}: expected skin shading on head/neck"
                );
            }
        }
    }

    #[test]
    fn stances_produce_distinct_limb_and_torso_transforms() {
        let mut snapshots: Vec<(CharacterStance, Vec<Vec3>)> = Vec::new();
        for stance in CharacterStance::ALL {
            let mut scene = Scene3d::default();
            let spec =
                GearedCharacterSpec::new("hero", HeroArchetype::Knight, stance, Vec3::ZERO, 0.0);
            let rig = mount_geared_character(&spec, &mut scene);
            let positions: Vec<Vec3> = rig.parts.iter().map(|&i| scene.cubes[i].position).collect();
            snapshots.push((stance, positions));
        }

        for i in 0..snapshots.len() {
            for j in (i + 1)..snapshots.len() {
                let (sa, pa) = &snapshots[i];
                let (sb, pb) = &snapshots[j];
                let max_delta = pa
                    .iter()
                    .zip(pb.iter())
                    .map(|(a, b)| a.distance(*b))
                    .fold(0.0_f32, f32::max);
                assert!(
                    max_delta > 0.12,
                    "stances {sa:?} and {sb:?} must have distinct pose transforms, max_delta={max_delta}"
                );
            }
        }
    }

    #[test]
    fn reposition_geared_character_translates_and_rotates_all_parts() {
        let mut scene = Scene3d::default();
        let spec = GearedCharacterSpec::new(
            "ranger",
            HeroArchetype::Ranger,
            CharacterStance::StairClimb,
            Vec3::ZERO,
            0.0,
        );
        let rig = mount_geared_character(&spec, &mut scene);
        let old_positions: Vec<Vec3> = rig.parts.iter().map(|&i| scene.cubes[i].position).collect();

        let new_pos = Vec3::new(12.0, 3.5, -7.0);
        reposition_geared_character(&rig, &mut scene, new_pos, FRAC_PI_2);

        for (k, &idx) in rig.parts.iter().enumerate() {
            let expected = new_pos + Quat::from_rotation_y(FRAC_PI_2) * old_positions[k];
            let actual = scene.cubes[idx].position;
            assert!(
                actual.distance(expected) < 1e-4,
                "part {k} expected {expected:?}, got {actual:?}"
            );
        }
    }
}
