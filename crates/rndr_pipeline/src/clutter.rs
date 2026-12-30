//! Declarative micro-clutter, architectural seam dressing, dockside cargo, and
//! shallow-cove seabed prop scattering for CRPG environments.
//!
//! [`scatter_clutter`] evaluates a deterministic [`ClutterScatterSpec`] — either
//! constructed in Rust or parsed from an `rndr-script`-style `scatter_clutter { ... }`
//! block via [`ClutterScatterSpec::from_script`] — against a [`Terrain`] and
//! `water_level`, then mounts grounded multi-part PBR props directly into a
//! [`Scene3d`] via [`ClutterScatterOutput::mount_in_scene`].

use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::fmt::Write as _;

use glam::{EulerRot, Quat, Vec2, Vec3};
use rndr_core::Color;
use rndr_motion::{Cube, Look, Scene3d, Shape, Terrain};
use serde::{Deserialize, Serialize};

/// Semantic micro-clutter prop archetype mounted into a CRPG world scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ClutterPropKind {
    /// Coiled hemp mooring rope resting on timber dock planks.
    CoiledRope,
    /// Plank-stave coopered oak barrel bound with dark forged-iron hoops.
    HoopedBarrel,
    /// Framed wooden cargo crate with corner battens and diagonal bracing.
    SupplyCrate,
    /// Tapered woven wicker market basket with arched carrying handle.
    WickerBasket,
    /// Cluster of 4–6 small angular grounded field stones and pebbles.
    ScatteredPebbles,
    /// Crossed mossy fallen branches and weathered firewood sticks.
    FallenTwigs,
    /// Chipped broken ashlar masonry blocks and debris near ruins or stairs.
    MasonryRubble,
    /// Clustered low weeds and grass tufts sprouting along wall/curb/plinth seams.
    SeamWeeds,
    /// Cast-iron camp cookpot resting over a ring of stones and warm embers.
    IronCauldron,
    /// Bound golden straw hay bale with twine ties and protruding wisps.
    HayBale,
    /// Smooth rounded wet river stones seated on a shallow cove seabed below `water_level`.
    SubmergedPebbles,
    /// Clustered swaying olive kelp/seaweed blades rooted on a shallow cove seabed.
    SubmergedSeaweed,
}

impl ClutterPropKind {
    /// Every supported [`ClutterPropKind`] variant in canonical order.
    pub const ALL: [Self; 12] = [
        Self::CoiledRope,
        Self::HoopedBarrel,
        Self::SupplyCrate,
        Self::WickerBasket,
        Self::ScatteredPebbles,
        Self::FallenTwigs,
        Self::MasonryRubble,
        Self::SeamWeeds,
        Self::IronCauldron,
        Self::HayBale,
        Self::SubmergedPebbles,
        Self::SubmergedSeaweed,
    ];

    /// Canonical PascalCase script identifier for this prop kind.
    pub const fn as_script_name(self) -> &'static str {
        match self {
            Self::CoiledRope => "CoiledRope",
            Self::HoopedBarrel => "HoopedBarrel",
            Self::SupplyCrate => "SupplyCrate",
            Self::WickerBasket => "WickerBasket",
            Self::ScatteredPebbles => "ScatteredPebbles",
            Self::FallenTwigs => "FallenTwigs",
            Self::MasonryRubble => "MasonryRubble",
            Self::SeamWeeds => "SeamWeeds",
            Self::IronCauldron => "IronCauldron",
            Self::HayBale => "HayBale",
            Self::SubmergedPebbles => "SubmergedPebbles",
            Self::SubmergedSeaweed => "SubmergedSeaweed",
        }
    }

    /// Parses a prop kind identifier (accepting PascalCase, snake_case, or case-insensitive forms).
    pub fn from_script_name(raw: &str) -> Result<Self, String> {
        let normalized: String = raw
            .chars()
            .filter(|c| !matches!(c, '_' | '-' | ' '))
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match normalized.as_str() {
            "coiledrope" | "rope" => Ok(Self::CoiledRope),
            "hoopedbarrel" | "barrel" => Ok(Self::HoopedBarrel),
            "supplycrate" | "crate" => Ok(Self::SupplyCrate),
            "wickerbasket" | "basket" => Ok(Self::WickerBasket),
            "scatteredpebbles" | "pebbles" => Ok(Self::ScatteredPebbles),
            "fallentwigs" | "twigs" => Ok(Self::FallenTwigs),
            "masonryrubble" | "rubble" => Ok(Self::MasonryRubble),
            "seamweeds" | "weeds" => Ok(Self::SeamWeeds),
            "ironcauldron" | "cauldron" => Ok(Self::IronCauldron),
            "haybale" | "hay" => Ok(Self::HayBale),
            "submergedpebbles" | "seabedpebbles" => Ok(Self::SubmergedPebbles),
            "submergedseaweed" | "seaweed" | "kelp" => Ok(Self::SubmergedSeaweed),
            _ => Err(format!("unknown ClutterPropKind '{raw}'")),
        }
    }
}

/// Spatial region governing where and how [`scatter_clutter`] places props.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClutterZone {
    /// Linear wall, fence, curb, or plinth seam running in XZ from `start` to `end`.
    WallSeam {
        /// Seam start coordinate `(x, z)` in world meters.
        start: Vec2,
        /// Seam end coordinate `(x, z)` in world meters.
        end: Vec2,
        /// Perpendicular offset from the seam line (positive = right of `start -> end`).
        offset: f32,
        /// Average prop count per linear meter along the seam.
        density: f32,
        /// Candidate prop kinds sampled deterministically along the seam.
        kinds: Vec<ClutterPropKind>,
    },
    /// Circular terrain patch centered at `center` with outer extent `radius`.
    Disc {
        /// Disc center `(x, z)` in world meters.
        center: Vec2,
        /// Disc outer radius in world meters.
        radius: f32,
        /// Average prop count per square meter of disc area.
        density: f32,
        /// Candidate prop kinds sampled deterministically inside the disc.
        kinds: Vec<ClutterPropKind>,
    },
    /// Elevated dock or pier boardwalk span at explicit 3D deck elevation.
    DeckSegment {
        /// Centerline start point `(x, deck_y, z)` at the top of the timber deck.
        start: Vec3,
        /// Centerline end point `(x, deck_y, z)` at the top of the timber deck.
        end: Vec3,
        /// Half-width of the timber deck in world meters.
        half_width: f32,
        /// Exact number of dockside props to place along this deck span.
        count: usize,
        /// Candidate prop kinds sampled deterministically on the deck.
        kinds: Vec<ClutterPropKind>,
    },
    /// Submerged shallow cove seabed region strictly beneath `water_level`.
    SeabedShallows {
        /// Search disc center `(x, z)` in world meters.
        center: Vec2,
        /// Search disc outer radius in world meters.
        radius: f32,
        /// Minimum water depth (`water_level - seabed_y`) in meters.
        min_depth: f32,
        /// Maximum water depth (`water_level - seabed_y`) in meters.
        max_depth: f32,
        /// Number of submerged seabed props to place.
        count: usize,
        /// Candidate prop kinds sampled deterministically on the seabed.
        kinds: Vec<ClutterPropKind>,
    },
}

/// Complete declarative micro-clutter specification consumed by [`scatter_clutter`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClutterScatterSpec {
    /// Deterministic master seed controlling placement, yaw, and scale variation.
    pub seed: u64,
    /// Ordered scatter zones evaluated against terrain and water level.
    pub zones: Vec<ClutterZone>,
}

impl ClutterScatterSpec {
    /// Creates an empty [`ClutterScatterSpec`] with the given deterministic `seed`.
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            zones: Vec::new(),
        }
    }

    /// Appends a [`ClutterZone`] to this scatter specification (builder style).
    #[must_use]
    pub fn with_zone(mut self, zone: ClutterZone) -> Self {
        self.zones.push(zone);
        self
    }

    /// Parses a concise declarative `rndr-script`-style `scatter_clutter { ... }` block.
    ///
    /// Supported statements (terminated by `;`):
    /// - `seed <u64>;`
    /// - `seam (x0, z0) -> (x1, z1) offset <f32> density <f32> [KindA, KindB];`
    /// - `disc (cx, cz) radius <f32> density <f32> [KindA, KindB];`
    /// - `dock (x0, y0, z0) -> (x1, y1, z1) half_width <f32> count <usize> [KindA, KindB];`
    ///   (`width <f32>` is accepted as an alias for `half_width`)
    /// - `seabed (cx, cz) radius <f32> depth <min>..<max> count <usize> [KindA, KindB];`
    pub fn from_script(script: &str) -> Result<Self, String> {
        let stripped = strip_script_comments(script);
        let trimmed = stripped.trim();
        let body = if let Some(rest) = trimmed.strip_prefix("scatter_clutter") {
            let rest = rest.trim();
            let inner = rest
                .strip_prefix('{')
                .and_then(|s| s.strip_suffix('}'))
                .ok_or_else(|| "expected '{ ... }' block after 'scatter_clutter'".to_string())?;
            inner.trim()
        } else {
            return Err("expected script to begin with 'scatter_clutter {'".to_string());
        };

        let mut seed = 1_u64;
        let mut zones = Vec::new();

        for raw_stmt in body.split(';') {
            let stmt = raw_stmt.trim();
            if stmt.is_empty() {
                continue;
            }
            if let Some(rest) = strip_keyword(stmt, "seed") {
                seed = rest
                    .trim()
                    .parse::<u64>()
                    .map_err(|err| format!("invalid seed '{}': {err}", rest.trim()))?;
            } else if let Some(rest) = strip_keyword(stmt, "seam") {
                zones.push(parse_seam_stmt(rest)?);
            } else if let Some(rest) = strip_keyword(stmt, "disc") {
                zones.push(parse_disc_stmt(rest)?);
            } else if let Some(rest) = strip_keyword(stmt, "dock") {
                zones.push(parse_dock_stmt(rest)?);
            } else if let Some(rest) = strip_keyword(stmt, "seabed") {
                zones.push(parse_seabed_stmt(rest)?);
            } else {
                return Err(format!("unrecognized scatter_clutter statement: '{stmt}'"));
            }
        }

        Ok(Self { seed, zones })
    }

    /// Formats this [`ClutterScatterSpec`] back into a canonical `scatter_clutter { ... }`
    /// script that round-trips losslessly through [`Self::from_script`].
    pub fn to_script(&self) -> String {
        let mut out = String::new();
        out.push_str("scatter_clutter {\n");
        let _ = writeln!(out, "    seed {};", self.seed);
        for zone in &self.zones {
            match zone {
                ClutterZone::WallSeam {
                    start,
                    end,
                    offset,
                    density,
                    kinds,
                } => {
                    let _ = writeln!(
                        out,
                        "    seam ({:.4}, {:.4}) -> ({:.4}, {:.4}) offset {:.4} density {:.4} [{}];",
                        start.x,
                        start.y,
                        end.x,
                        end.y,
                        offset,
                        density,
                        format_kind_list(kinds)
                    );
                }
                ClutterZone::Disc {
                    center,
                    radius,
                    density,
                    kinds,
                } => {
                    let _ = writeln!(
                        out,
                        "    disc ({:.4}, {:.4}) radius {:.4} density {:.4} [{}];",
                        center.x,
                        center.y,
                        radius,
                        density,
                        format_kind_list(kinds)
                    );
                }
                ClutterZone::DeckSegment {
                    start,
                    end,
                    half_width,
                    count,
                    kinds,
                } => {
                    let _ = writeln!(
                        out,
                        "    dock ({:.4}, {:.4}, {:.4}) -> ({:.4}, {:.4}, {:.4}) half_width {:.4} count {} [{}];",
                        start.x,
                        start.y,
                        start.z,
                        end.x,
                        end.y,
                        end.z,
                        half_width,
                        count,
                        format_kind_list(kinds)
                    );
                }
                ClutterZone::SeabedShallows {
                    center,
                    radius,
                    min_depth,
                    max_depth,
                    count,
                    kinds,
                } => {
                    let _ = writeln!(
                        out,
                        "    seabed ({:.4}, {:.4}) radius {:.4} depth {:.4}..{:.4} count {} [{}];",
                        center.x,
                        center.y,
                        radius,
                        min_depth,
                        max_depth,
                        count,
                        format_kind_list(kinds)
                    );
                }
            }
        }
        out.push('}');
        out
    }
}

/// A single resolved, world-grounded micro-clutter instance ready to mount.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClutterInstance {
    /// Semantic clutter prop archetype.
    pub kind: ClutterPropKind,
    /// Grounded world-space base position `(x, y, z)`.
    pub position: Vec3,
    /// Horizontal Y-axis orientation angle in radians.
    pub yaw: f32,
    /// Uniform prop scale multiplier.
    pub scale: f32,
}

/// Resolved collection of grounded clutter instances produced by [`scatter_clutter`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClutterScatterOutput {
    /// Deterministically placed clutter prop instances.
    pub instances: Vec<ClutterInstance>,
}

impl ClutterScatterOutput {
    /// Mounts every scattered prop as a multi-part grounded PBR assembly into `scene.cubes`.
    ///
    /// Returns the total number of primitive parts appended to `scene.cubes`.
    pub fn mount_in_scene(&self, scene: &mut Scene3d) -> usize {
        let start_len = scene.cubes.len();
        for (idx, inst) in self.instances.iter().enumerate() {
            mount_clutter_instance(scene, *inst, idx as u64);
        }
        scene.cubes.len().saturating_sub(start_len)
    }
}

// ---------------------------------------------------------------------------
// Deterministic SplitMix64 RNG & Scatter Evaluation
// ---------------------------------------------------------------------------

struct ClutterRng {
    state: u64,
}

impl ClutterRng {
    fn new(seed: u64) -> Self {
        let s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xBF58_476D_1CE4_E5B9;
        Self {
            state: if s == 0 { 0xD1B5_4A32_D192_ED03 } else { s },
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_f32(&mut self) -> f32 {
        let bits = (self.next_u64() >> 40) as u32;
        (bits as f32) / ((1_u32 << 24) as f32)
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }

    fn signed(&mut self, amp: f32) -> f32 {
        (self.next_f32() * 2.0 - 1.0) * amp
    }

    fn pick_kind(&mut self, kinds: &[ClutterPropKind]) -> Option<ClutterPropKind> {
        if kinds.is_empty() {
            return None;
        }
        let idx = (self.next_u64() as usize) % kinds.len();
        Some(kinds[idx])
    }
}

/// Evaluates `spec` against `terrain` and `water_level`, producing deterministic,
/// surface-grounded [`ClutterInstance`] placements across all configured zones.
pub fn scatter_clutter(
    spec: &ClutterScatterSpec,
    terrain: &Terrain,
    water_level: f32,
) -> ClutterScatterOutput {
    let mut rng = ClutterRng::new(spec.seed);
    let mut instances = Vec::new();
    let water_y = if water_level.is_finite() {
        water_level
    } else {
        0.0
    };

    for zone in &spec.zones {
        match zone {
            ClutterZone::WallSeam {
                start,
                end,
                offset,
                density,
                kinds,
            } => {
                if kinds.is_empty() || !density.is_finite() || *density <= 0.0 {
                    continue;
                }
                let delta = *end - *start;
                let len = delta.length();
                if len <= 1e-4 {
                    continue;
                }
                let dir = delta / len;
                let right = Vec2::new(-dir.y, dir.x);
                let seam_yaw = dir.x.atan2(dir.y);
                let count = ((len * density).round() as usize).clamp(1, 256);
                let step = len / count as f32;

                for i in 0..count {
                    let Some(kind) = rng.pick_kind(kinds) else {
                        break;
                    };
                    let along = ((i as f32 + 0.5) * step + rng.signed(step * 0.34)).clamp(0.0, len);
                    let perp = *offset + rng.signed(0.14);
                    let xz = *start + dir * along + right * perp;
                    let y = terrain.height_at(xz.x, xz.y);
                    if y < water_y + 0.04 {
                        continue;
                    }
                    let yaw = match kind {
                        ClutterPropKind::SupplyCrate | ClutterPropKind::HayBale => {
                            seam_yaw + rng.signed(0.24)
                        }
                        _ => rng.range(0.0, TAU),
                    };
                    instances.push(ClutterInstance {
                        kind,
                        position: Vec3::new(xz.x, y, xz.y),
                        yaw,
                        scale: prop_scale_for(kind, &mut rng),
                    });
                }
            }
            ClutterZone::Disc {
                center,
                radius,
                density,
                kinds,
            } => {
                if kinds.is_empty()
                    || !radius.is_finite()
                    || *radius <= 0.05
                    || !density.is_finite()
                    || *density <= 0.0
                {
                    continue;
                }
                let area = PI * radius * radius;
                let target = ((area * density).round() as usize).clamp(1, 256);
                let max_attempts = target.saturating_mul(4).max(8);
                let mut placed = 0usize;

                for _ in 0..max_attempts {
                    if placed >= target {
                        break;
                    }
                    let angle = rng.range(0.0, TAU);
                    let dist = rng.next_f32().sqrt() * *radius;
                    let xz = *center + Vec2::new(angle.cos() * dist, angle.sin() * dist);
                    let y = terrain.height_at(xz.x, xz.y);
                    if y < water_y + 0.05 {
                        continue;
                    }
                    let Some(kind) = rng.pick_kind(kinds) else {
                        break;
                    };
                    instances.push(ClutterInstance {
                        kind,
                        position: Vec3::new(xz.x, y, xz.y),
                        yaw: rng.range(0.0, TAU),
                        scale: prop_scale_for(kind, &mut rng),
                    });
                    placed += 1;
                }
            }
            ClutterZone::DeckSegment {
                start,
                end,
                half_width,
                count,
                kinds,
            } => {
                if kinds.is_empty() || *count == 0 {
                    continue;
                }
                let span = *end - *start;
                let horiz = Vec2::new(span.x, span.z);
                let len = horiz.length();
                let dir_xz = if len > 1e-4 { horiz / len } else { Vec2::Y };
                let right_xz = Vec2::new(-dir_xz.y, dir_xz.x);
                let deck_yaw = dir_xz.x.atan2(dir_xz.y);
                let hw = half_width.abs().clamp(0.25, 8.0);
                let capped = (*count).min(128);

                for i in 0..capped {
                    let Some(kind) = rng.pick_kind(kinds) else {
                        break;
                    };
                    let t = ((i as f32 + 0.5) / capped as f32 + rng.signed(0.25 / capped as f32))
                        .clamp(0.04, 0.96);
                    let base = start.lerp(*end, t);
                    // Bias cargo & mooring rope toward dock edges so the central walkway stays open.
                    let side = if i % 2 == 0 { 1.0_f32 } else { -1.0_f32 };
                    let edge_frac = rng.range(0.46, 0.84);
                    let lat = right_xz * (side * hw * edge_frac);
                    let pos = Vec3::new(base.x + lat.x, base.y, base.z + lat.y);
                    let yaw = match kind {
                        ClutterPropKind::SupplyCrate => deck_yaw + rng.signed(0.22),
                        _ => rng.range(0.0, TAU),
                    };
                    instances.push(ClutterInstance {
                        kind,
                        position: pos,
                        yaw,
                        scale: prop_scale_for(kind, &mut rng),
                    });
                }
            }
            ClutterZone::SeabedShallows {
                center,
                radius,
                min_depth,
                max_depth,
                count,
                kinds,
            } => {
                if kinds.is_empty() || *count == 0 || !radius.is_finite() || *radius <= 0.05 {
                    continue;
                }
                let lo_depth = min_depth.max(0.06);
                let hi_depth = max_depth.max(lo_depth + 0.05);
                let capped = (*count).min(256);
                let max_attempts = capped.saturating_mul(8).max(16);
                let mut placed = 0usize;

                for _ in 0..max_attempts {
                    if placed >= capped {
                        break;
                    }
                    let angle = rng.range(0.0, TAU);
                    let dist = rng.next_f32().sqrt() * *radius;
                    let xz = *center + Vec2::new(angle.cos() * dist, angle.sin() * dist);
                    let seabed_y = terrain.height_at(xz.x, xz.y);
                    let depth = water_y - seabed_y;
                    if depth < lo_depth || depth > hi_depth {
                        continue;
                    }
                    let Some(kind) = rng.pick_kind(kinds) else {
                        break;
                    };
                    instances.push(ClutterInstance {
                        kind,
                        position: Vec3::new(xz.x, seabed_y, xz.y),
                        yaw: rng.range(0.0, TAU),
                        scale: prop_scale_for(kind, &mut rng),
                    });
                    placed += 1;
                }

                // If the sampled terrain disc was mostly deeper/shallower than the band,
                // clamp remaining seabed placements strictly below `water_level - lo_depth`.
                while placed < capped {
                    let angle = rng.range(0.0, TAU);
                    let dist = rng.next_f32().sqrt() * *radius;
                    let xz = *center + Vec2::new(angle.cos() * dist, angle.sin() * dist);
                    let ter_y = terrain.height_at(xz.x, xz.y);
                    let clamped_y = ter_y.clamp(water_y - hi_depth, water_y - lo_depth);
                    let Some(kind) = rng.pick_kind(kinds) else {
                        break;
                    };
                    instances.push(ClutterInstance {
                        kind,
                        position: Vec3::new(xz.x, clamped_y, xz.y),
                        yaw: rng.range(0.0, TAU),
                        scale: prop_scale_for(kind, &mut rng),
                    });
                    placed += 1;
                }
            }
        }
    }

    ClutterScatterOutput { instances }
}

fn prop_scale_for(kind: ClutterPropKind, rng: &mut ClutterRng) -> f32 {
    match kind {
        ClutterPropKind::CoiledRope => rng.range(0.86, 1.18),
        ClutterPropKind::HoopedBarrel => rng.range(0.90, 1.12),
        ClutterPropKind::SupplyCrate => rng.range(0.88, 1.14),
        ClutterPropKind::WickerBasket => rng.range(0.85, 1.15),
        ClutterPropKind::ScatteredPebbles => rng.range(0.78, 1.25),
        ClutterPropKind::FallenTwigs => rng.range(0.82, 1.24),
        ClutterPropKind::MasonryRubble => rng.range(0.80, 1.22),
        ClutterPropKind::SeamWeeds => rng.range(0.82, 1.26),
        ClutterPropKind::IronCauldron => rng.range(0.92, 1.08),
        ClutterPropKind::HayBale => rng.range(0.90, 1.12),
        ClutterPropKind::SubmergedPebbles => rng.range(0.82, 1.28),
        ClutterPropKind::SubmergedSeaweed => rng.range(0.84, 1.24),
    }
}

// ---------------------------------------------------------------------------
// Multi-Part Grounded PBR Prop Mounting
// ---------------------------------------------------------------------------

#[inline]
fn pbr_rgb(r: f32, g: f32, b: f32) -> Color {
    Color::rgb(r, g, b) // design-lint: World-space 3D clutter prop PBR albedo pigment.
}

#[inline]
fn matte_look(roughness: f32) -> Look {
    Look {
        roughness: Some(roughness),
        shine: (1.0 - roughness) * 0.25,
        ..Look::default()
    }
}

#[inline]
fn metal_look(metallic: f32, roughness: f32) -> Look {
    Look {
        metallic,
        roughness: Some(roughness),
        shine: (1.0 - roughness) * 0.75,
        clearcoat: 0.10,
        ..Look::default()
    }
}

#[inline]
fn wet_look(roughness: f32) -> Look {
    Look {
        roughness: Some(roughness),
        shine: 0.52,
        clearcoat: 0.45,
        ..Look::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn push_local_part(
    scene: &mut Scene3d,
    base_pos: Vec3,
    base_rot: Quat,
    scale: f32,
    shape: Shape,
    local_pos: Vec3,
    local_rot: Quat,
    local_scale: Vec3,
    color: Color,
    look: Look,
) {
    scene.cubes.push(Cube {
        shape,
        position: base_pos + base_rot * (local_pos * scale),
        rotation: (base_rot * local_rot).normalize(),
        scale: (local_scale * scale).max(Vec3::splat(0.01)),
        color,
        look,
        ..Cube::default()
    });
}

fn mount_clutter_instance(scene: &mut Scene3d, inst: ClutterInstance, ordinal: u64) {
    let mut rng = ClutterRng::new(
        ordinal
            .wrapping_mul(0x517C_C1B7_2722_0A95)
            .wrapping_add(inst.kind as u64 + 17),
    );
    let base_rot = Quat::from_rotation_y(inst.yaw);
    let s = inst.scale.clamp(0.35, 3.0);
    let p = inst.position;

    match inst.kind {
        ClutterPropKind::CoiledRope => {
            let hemp_outer = pbr_rgb(0.62, 0.52, 0.34);
            let hemp_inner = pbr_rgb(0.54, 0.44, 0.28);
            let rope_look = matte_look(0.92);
            // Stacked concentric hemp rope coils + trailing dock tie-off tail.
            for tier in 0..3 {
                let y = 0.032 + tier as f32 * 0.044;
                let diam = 0.56 - tier as f32 * 0.09;
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Cylinder,
                    Vec3::new(rng.signed(0.012), y, rng.signed(0.012)),
                    Quat::IDENTITY,
                    Vec3::new(diam, 0.052, diam),
                    if tier % 2 == 0 {
                        hemp_outer
                    } else {
                        hemp_inner
                    },
                    rope_look,
                );
            }
            // Recessed dark rope-center hollow.
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cylinder,
                Vec3::new(0.0, 0.09, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.18, 0.14, 0.18),
                pbr_rgb(0.18, 0.15, 0.11),
                matte_look(0.96),
            );
            // Loose coiled tail snaking out across the planks.
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cylinder,
                Vec3::new(0.34, 0.028, 0.16),
                Quat::from_euler(EulerRot::YXZ, 0.45, FRAC_PI_2, 0.0),
                Vec3::new(0.055, 0.46, 0.055),
                hemp_outer,
                rope_look,
            );
        }
        ClutterPropKind::HoopedBarrel => {
            let oak = pbr_rgb(0.38, 0.25, 0.14);
            let oak_lid = pbr_rgb(0.31, 0.20, 0.11);
            let iron = pbr_rgb(0.17, 0.18, 0.20);
            let tilt = Quat::from_euler(EulerRot::YXZ, 0.0, rng.signed(0.03), rng.signed(0.03));
            // Bulged coopered oak belly + upper/lower stave tapers.
            push_local_part(
                scene,
                p,
                base_rot * tilt,
                s,
                Shape::Cylinder,
                Vec3::new(0.0, 0.37, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.56, 0.72, 0.56),
                oak,
                matte_look(0.82),
            );
            push_local_part(
                scene,
                p,
                base_rot * tilt,
                s,
                Shape::Cylinder,
                Vec3::new(0.0, 0.37, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.61, 0.36, 0.61),
                oak,
                matte_look(0.80),
            );
            // Recessed top wooden head.
            push_local_part(
                scene,
                p,
                base_rot * tilt,
                s,
                Shape::Cylinder,
                Vec3::new(0.0, 0.72, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.50, 0.04, 0.50),
                oak_lid,
                matte_look(0.88),
            );
            // Three forged-iron barrel hoops.
            for &(hy, diam) in &[(0.14_f32, 0.59_f32), (0.37, 0.635), (0.61, 0.59)] {
                push_local_part(
                    scene,
                    p,
                    base_rot * tilt,
                    s,
                    Shape::Cylinder,
                    Vec3::new(0.0, hy, 0.0),
                    Quat::IDENTITY,
                    Vec3::new(diam, 0.045, diam),
                    iron,
                    metal_look(0.86, 0.36),
                );
            }
        }
        ClutterPropKind::SupplyCrate => {
            let plank = pbr_rgb(0.47, 0.34, 0.20);
            let frame = pbr_rgb(0.32, 0.22, 0.13);
            let iron_pin = pbr_rgb(0.20, 0.21, 0.23);
            // Inner plank box.
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cube,
                Vec3::new(0.0, 0.34, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.68, 0.64, 0.68),
                plank,
                matte_look(0.84),
            );
            // 4 vertical corner framing battens.
            for sx in [-1.0_f32, 1.0_f32] {
                for sz in [-1.0_f32, 1.0_f32] {
                    push_local_part(
                        scene,
                        p,
                        base_rot,
                        s,
                        Shape::Cube,
                        Vec3::new(sx * 0.33, 0.34, sz * 0.33),
                        Quat::IDENTITY,
                        Vec3::new(0.08, 0.68, 0.08),
                        frame,
                        matte_look(0.80),
                    );
                }
            }
            // Top & bottom rim battens + front diagonal cross-brace.
            for by in [0.05_f32, 0.64_f32] {
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Cube,
                    Vec3::new(0.0, by, 0.0),
                    Quat::IDENTITY,
                    Vec3::new(0.74, 0.07, 0.74),
                    frame,
                    matte_look(0.80),
                );
            }
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cube,
                Vec3::new(0.0, 0.34, 0.35),
                Quat::from_rotation_z(0.72),
                Vec3::new(0.07, 0.78, 0.04),
                frame,
                matte_look(0.82),
            );
            // Forged iron corner clasp.
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cube,
                Vec3::new(0.0, 0.64, 0.37),
                Quat::IDENTITY,
                Vec3::new(0.14, 0.08, 0.03),
                iron_pin,
                metal_look(0.82, 0.38),
            );
        }
        ClutterPropKind::WickerBasket => {
            let wicker_light = pbr_rgb(0.62, 0.47, 0.26);
            let wicker_rim = pbr_rgb(0.49, 0.36, 0.19);
            let dark_inside = pbr_rgb(0.22, 0.16, 0.09);
            // Tapered woven basket lower & upper rings.
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cylinder,
                Vec3::new(0.0, 0.14, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.40, 0.28, 0.40),
                wicker_light,
                matte_look(0.90),
            );
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cylinder,
                Vec3::new(0.0, 0.34, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.48, 0.22, 0.48),
                wicker_light,
                matte_look(0.90),
            );
            // Braided top rim collar + hollow interior shadow.
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cylinder,
                Vec3::new(0.0, 0.45, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.52, 0.06, 0.52),
                wicker_rim,
                matte_look(0.88),
            );
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cylinder,
                Vec3::new(0.0, 0.46, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.42, 0.05, 0.42),
                dark_inside,
                matte_look(0.96),
            );
            // Arched carrying handle bridge.
            for sx in [-1.0_f32, 1.0_f32] {
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Cube,
                    Vec3::new(sx * 0.22, 0.56, 0.0),
                    Quat::from_rotation_z(-sx * 0.22),
                    Vec3::new(0.04, 0.24, 0.05),
                    wicker_rim,
                    matte_look(0.88),
                );
            }
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cube,
                Vec3::new(0.0, 0.67, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.40, 0.045, 0.05),
                wicker_rim,
                matte_look(0.88),
            );
        }
        ClutterPropKind::ScatteredPebbles => {
            // Cluster of 5 small angular grounded coastal stones.
            for i in 0..5 {
                let ang = (i as f32 / 5.0) * TAU + rng.signed(0.45);
                let dist = if i == 0 { 0.04 } else { rng.range(0.14, 0.36) };
                let sx = rng.range(0.10, 0.22);
                let sy = rng.range(0.06, 0.13);
                let sz = rng.range(0.10, 0.20);
                let shade = rng.range(0.36, 0.54);
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    if i % 2 == 0 {
                        Shape::Cube
                    } else {
                        Shape::Sphere
                    },
                    Vec3::new(ang.cos() * dist, sy * 0.38, ang.sin() * dist),
                    Quat::from_euler(
                        EulerRot::YXZ,
                        rng.range(0.0, TAU),
                        rng.signed(0.32),
                        rng.signed(0.28),
                    ),
                    Vec3::new(sx, sy, sz),
                    pbr_rgb(shade, shade * 0.96, shade * 0.89),
                    matte_look(0.88),
                );
            }
        }
        ClutterPropKind::FallenTwigs => {
            let bark_a = pbr_rgb(0.28, 0.21, 0.14);
            let bark_b = pbr_rgb(0.23, 0.24, 0.15);
            for i in 0..4 {
                let yaw = (i as f32) * 0.82 + rng.signed(0.35);
                let len = rng.range(0.45, 0.85);
                let thick = rng.range(0.035, 0.065);
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Cylinder,
                    Vec3::new(
                        rng.signed(0.18),
                        thick * 0.55 + i as f32 * 0.012,
                        rng.signed(0.18),
                    ),
                    Quat::from_euler(EulerRot::YXZ, yaw, FRAC_PI_2 + rng.signed(0.08), 0.0),
                    Vec3::new(thick, len, thick),
                    if i % 2 == 0 { bark_a } else { bark_b },
                    matte_look(0.91),
                );
            }
        }
        ClutterPropKind::MasonryRubble => {
            // Chipped canted limestone/granite masonry chunks + mortar dust stone.
            for i in 0..4 {
                let ang = (i as f32 / 4.0) * TAU + rng.signed(0.40);
                let dist = if i == 0 { 0.05 } else { rng.range(0.18, 0.42) };
                let bx = rng.range(0.18, 0.36);
                let by = rng.range(0.12, 0.24);
                let bz = rng.range(0.16, 0.30);
                let tone = rng.range(0.42, 0.56);
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Cube,
                    Vec3::new(ang.cos() * dist, by * 0.42, ang.sin() * dist),
                    Quat::from_euler(
                        EulerRot::YXZ,
                        rng.range(0.0, TAU),
                        rng.signed(0.36),
                        rng.signed(0.32),
                    ),
                    Vec3::new(bx, by, bz),
                    pbr_rgb(tone, tone * 0.96, tone * 0.88),
                    matte_look(0.86),
                );
            }
        }
        ClutterPropKind::SeamWeeds => {
            // 6 splayed layered green/olive weed & grass blades hugging wall/curb seams.
            let greens = [
                pbr_rgb(0.18, 0.34, 0.12),
                pbr_rgb(0.24, 0.39, 0.14),
                pbr_rgb(0.29, 0.36, 0.13),
            ];
            for i in 0..6 {
                let ang = (i as f32 / 6.0) * TAU + rng.signed(0.35);
                let h = rng.range(0.22, 0.46);
                let w = rng.range(0.055, 0.095);
                let tilt = rng.range(0.22, 0.52);
                let spread = rng.range(0.05, 0.18);
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Cube,
                    Vec3::new(ang.cos() * spread, h * 0.42, ang.sin() * spread),
                    Quat::from_euler(EulerRot::YXZ, ang, tilt, rng.signed(0.15)),
                    Vec3::new(w, h, 0.025),
                    greens[i % greens.len()],
                    matte_look(0.88),
                );
            }
        }
        ClutterPropKind::IronCauldron => {
            let cast_iron = pbr_rgb(0.13, 0.14, 0.16);
            let stone = pbr_rgb(0.38, 0.36, 0.33);
            let ember = pbr_rgb(0.95, 0.36, 0.08);
            // Ring of hearth stones + glowing ember bed.
            for i in 0..5 {
                let ang = (i as f32 / 5.0) * TAU;
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Cube,
                    Vec3::new(ang.cos() * 0.38, 0.07, ang.sin() * 0.38),
                    Quat::from_rotation_y(ang + 0.3),
                    Vec3::new(0.20, 0.14, 0.16),
                    stone,
                    matte_look(0.90),
                );
            }
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cylinder,
                Vec3::new(0.0, 0.04, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.42, 0.07, 0.42),
                ember,
                Look {
                    glow: 0.72,
                    roughness: Some(0.85),
                    ..Look::default()
                },
            );
            // Cast-iron cauldron belly + flared lip + side bail rings.
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Sphere,
                Vec3::new(0.0, 0.36, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.56, 0.48, 0.56),
                cast_iron,
                metal_look(0.78, 0.42),
            );
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cylinder,
                Vec3::new(0.0, 0.58, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.52, 0.07, 0.52),
                cast_iron,
                metal_look(0.82, 0.38),
            );
        }
        ClutterPropKind::HayBale => {
            let straw = pbr_rgb(0.68, 0.55, 0.25);
            let straw_wisp = pbr_rgb(0.74, 0.62, 0.30);
            let twine = pbr_rgb(0.36, 0.27, 0.16);
            // Bound straw bale core.
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Cube,
                Vec3::new(0.0, 0.28, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.92, 0.54, 0.58),
                straw,
                matte_look(0.94),
            );
            // Two dark hemp twine bindings around the bale.
            for sx in [-0.26_f32, 0.26_f32] {
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Cube,
                    Vec3::new(sx, 0.28, 0.0),
                    Quat::IDENTITY,
                    Vec3::new(0.04, 0.57, 0.61),
                    twine,
                    matte_look(0.90),
                );
            }
            // Loose jutting straw bundle ends breaking up the rectangular silhouette.
            for sx in [-1.0_f32, 1.0_f32] {
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Cube,
                    Vec3::new(sx * 0.48, 0.26 + rng.signed(0.05), rng.signed(0.10)),
                    Quat::from_euler(EulerRot::YXZ, rng.signed(0.25), 0.0, rng.signed(0.18)),
                    Vec3::new(0.16, 0.38, 0.42),
                    straw_wisp,
                    matte_look(0.95),
                );
            }
        }
        ClutterPropKind::SubmergedPebbles => {
            // 5 smooth wet dark river stones seated cleanly on the shallow cove floor.
            for i in 0..5 {
                let ang = (i as f32 / 5.0) * TAU + rng.signed(0.42);
                let dist = if i == 0 { 0.04 } else { rng.range(0.18, 0.46) };
                let rx = rng.range(0.16, 0.34);
                let ry = rng.range(0.08, 0.16);
                let rz = rng.range(0.15, 0.30);
                let shade = rng.range(0.20, 0.34);
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Sphere,
                    Vec3::new(ang.cos() * dist, ry * 0.36, ang.sin() * dist),
                    Quat::from_euler(EulerRot::YXZ, rng.range(0.0, TAU), rng.signed(0.18), 0.0),
                    Vec3::new(rx, ry, rz),
                    pbr_rgb(shade * 0.90, shade * 1.02, shade * 0.96),
                    wet_look(0.24),
                );
            }
        }
        ClutterPropKind::SubmergedSeaweed => {
            // Anchor seabed stone + 6 curved olive-teal swaying kelp fronds.
            push_local_part(
                scene,
                p,
                base_rot,
                s,
                Shape::Sphere,
                Vec3::new(0.0, 0.06, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.28, 0.13, 0.26),
                pbr_rgb(0.20, 0.24, 0.22),
                wet_look(0.28),
            );
            let kelp_tones = [
                pbr_rgb(0.12, 0.28, 0.16),
                pbr_rgb(0.16, 0.34, 0.18),
                pbr_rgb(0.10, 0.24, 0.17),
            ];
            for i in 0..6 {
                let ang = (i as f32 / 6.0) * TAU + rng.signed(0.32);
                let frond_h = rng.range(0.38, 0.72);
                let lean = rng.range(0.20, 0.44);
                push_local_part(
                    scene,
                    p,
                    base_rot,
                    s,
                    Shape::Cube,
                    Vec3::new(ang.cos() * 0.08, frond_h * 0.48, ang.sin() * 0.08),
                    Quat::from_euler(EulerRot::YXZ, ang, lean, rng.signed(0.18)),
                    Vec3::new(0.07, frond_h, 0.02),
                    kelp_tones[i % kelp_tones.len()],
                    wet_look(0.32),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Declarative `scatter_clutter { ... }` Script Parser
// ---------------------------------------------------------------------------

fn format_kind_list(kinds: &[ClutterPropKind]) -> String {
    kinds
        .iter()
        .map(|k| k.as_script_name())
        .collect::<Vec<_>>()
        .join(", ")
}

fn strip_script_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let mut cut = line.len();
        if let Some(pos) = line.find("//") {
            cut = cut.min(pos);
        }
        if let Some(pos) = line.find('#') {
            cut = cut.min(pos);
        }
        out.push_str(&line[..cut]);
        out.push('\n');
    }
    out
}

fn strip_keyword<'a>(input: &'a str, kw: &str) -> Option<&'a str> {
    let rest = input.strip_prefix(kw)?;
    if rest.is_empty() || rest.starts_with(|c: char| c.is_whitespace() || c == '(') {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn parse_parenthesized_floats(input: &str, expected: usize) -> Result<(Vec<f32>, &str), String> {
    let s = input.trim_start();
    let rest = s
        .strip_prefix('(')
        .ok_or_else(|| format!("expected '(' before vector in '{s}'"))?;
    let close = rest
        .find(')')
        .ok_or_else(|| format!("missing closing ')' in '{s}'"))?;
    let inner = &rest[..close];
    let after = rest[close + 1..].trim_start();
    let parts: Vec<&str> = inner
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() != expected {
        return Err(format!(
            "expected {expected} coordinates in '({inner})', got {}",
            parts.len()
        ));
    }
    let mut vals = Vec::with_capacity(expected);
    for p in parts {
        let v = p
            .parse::<f32>()
            .map_err(|err| format!("invalid float '{p}': {err}"))?;
        if !v.is_finite() {
            return Err(format!("non-finite float '{p}'"));
        }
        vals.push(v);
    }
    Ok((vals, after))
}

fn parse_vec2(input: &str) -> Result<(Vec2, &str), String> {
    let (v, rest) = parse_parenthesized_floats(input, 2)?;
    Ok((Vec2::new(v[0], v[1]), rest))
}

fn parse_vec3(input: &str) -> Result<(Vec3, &str), String> {
    let (v, rest) = parse_parenthesized_floats(input, 3)?;
    Ok((Vec3::new(v[0], v[1], v[2]), rest))
}

fn extract_bracket_kinds(input: &str) -> Result<(&str, Vec<ClutterPropKind>), String> {
    let open = input
        .find('[')
        .ok_or_else(|| format!("missing '[Kind, ...]' prop list in '{input}'"))?;
    let close = input[open + 1..]
        .find(']')
        .map(|i| open + 1 + i)
        .ok_or_else(|| format!("unterminated '[' prop list in '{input}'"))?;
    let inside = &input[open + 1..close];
    let mut kinds = Vec::new();
    for tok in inside
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        kinds.push(ClutterPropKind::from_script_name(tok)?);
    }
    if kinds.is_empty() {
        return Err("prop kind list '[...]' must contain at least one kind".to_string());
    }
    Ok((input[..open].trim(), kinds))
}

fn parse_f32_param(
    tokens: &[&str],
    keys: &[&str],
    default_val: Option<f32>,
) -> Result<f32, String> {
    for idx in 0..tokens.len() {
        if keys.contains(&tokens[idx]) {
            let raw = tokens
                .get(idx + 1)
                .ok_or_else(|| format!("missing value after '{}'", tokens[idx]))?;
            let val = raw
                .parse::<f32>()
                .map_err(|err| format!("invalid float '{raw}' for '{}': {err}", tokens[idx]))?;
            return Ok(val);
        }
    }
    default_val.ok_or_else(|| format!("missing required parameter '{}'", keys[0]))
}

fn parse_usize_param(
    tokens: &[&str],
    keys: &[&str],
    default_val: Option<usize>,
) -> Result<usize, String> {
    for idx in 0..tokens.len() {
        if keys.contains(&tokens[idx]) {
            let raw = tokens
                .get(idx + 1)
                .ok_or_else(|| format!("missing value after '{}'", tokens[idx]))?;
            let val = raw
                .parse::<usize>()
                .map_err(|err| format!("invalid integer '{raw}' for '{}': {err}", tokens[idx]))?;
            return Ok(val);
        }
    }
    default_val.ok_or_else(|| format!("missing required parameter '{}'", keys[0]))
}

fn parse_seam_stmt(rest: &str) -> Result<ClutterZone, String> {
    let (start, rest) = parse_vec2(rest)?;
    let rest = rest
        .strip_prefix("->")
        .ok_or_else(|| format!("expected '->' between seam endpoints in '{rest}'"))?
        .trim_start();
    let (end, rest) = parse_vec2(rest)?;
    let (params_str, kinds) = extract_bracket_kinds(rest)?;
    let tokens: Vec<&str> = params_str.split_whitespace().collect();
    let offset = parse_f32_param(&tokens, &["offset"], Some(0.0))?;
    let density = parse_f32_param(&tokens, &["density"], Some(1.0))?;
    Ok(ClutterZone::WallSeam {
        start,
        end,
        offset,
        density,
        kinds,
    })
}

fn parse_disc_stmt(rest: &str) -> Result<ClutterZone, String> {
    let (center, rest) = parse_vec2(rest)?;
    let (params_str, kinds) = extract_bracket_kinds(rest)?;
    let tokens: Vec<&str> = params_str.split_whitespace().collect();
    let radius = parse_f32_param(&tokens, &["radius", "r"], None)?;
    let density = parse_f32_param(&tokens, &["density"], Some(0.5))?;
    Ok(ClutterZone::Disc {
        center,
        radius,
        density,
        kinds,
    })
}

fn parse_dock_stmt(rest: &str) -> Result<ClutterZone, String> {
    let (start, rest) = parse_vec3(rest)?;
    let rest = rest
        .strip_prefix("->")
        .ok_or_else(|| format!("expected '->' between dock endpoints in '{rest}'"))?
        .trim_start();
    let (end, rest) = parse_vec3(rest)?;
    let (params_str, kinds) = extract_bracket_kinds(rest)?;
    let tokens: Vec<&str> = params_str.split_whitespace().collect();
    let half_width = parse_f32_param(&tokens, &["half_width", "width"], Some(1.2))?;
    let count = parse_usize_param(&tokens, &["count"], Some(6))?;
    Ok(ClutterZone::DeckSegment {
        start,
        end,
        half_width,
        count,
        kinds,
    })
}

fn parse_seabed_stmt(rest: &str) -> Result<ClutterZone, String> {
    let (center, rest) = parse_vec2(rest)?;
    let (params_str, kinds) = extract_bracket_kinds(rest)?;
    let tokens: Vec<&str> = params_str.split_whitespace().collect();
    let radius = parse_f32_param(&tokens, &["radius", "r"], None)?;
    let count = parse_usize_param(&tokens, &["count"], Some(10))?;

    let mut min_depth = 0.2_f32;
    let mut max_depth = 1.6_f32;
    if let Some(pos) = tokens.iter().position(|&t| t == "depth") {
        let range_tok = tokens
            .get(pos + 1)
            .ok_or_else(|| "missing '<min>..<max>' after 'depth'".to_string())?;
        let (a, b) = range_tok
            .split_once("..")
            .ok_or_else(|| format!("expected '<min>..<max>' depth range, got '{range_tok}'"))?;
        min_depth = a
            .parse::<f32>()
            .map_err(|err| format!("invalid min depth '{a}': {err}"))?;
        max_depth = b
            .parse::<f32>()
            .map_err(|err| format!("invalid max depth '{b}': {err}"))?;
    }

    Ok(ClutterZone::SeabedShallows {
        center,
        radius,
        min_depth,
        max_depth,
        count,
        kinds,
    })
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn test_coastal_terrain() -> Terrain {
        let mut terrain = Terrain {
            size: 64.0,
            resolution: 32,
            height_scale: 4.0,
            ..Default::default()
        };
        terrain.ensure_heights();
        terrain
    }

    #[test]
    fn scatter_clutter_is_strictly_deterministic() {
        let terrain = test_coastal_terrain();
        let spec = ClutterScatterSpec::new(2026)
            .with_zone(ClutterZone::WallSeam {
                start: Vec2::new(-8.0, 2.0),
                end: Vec2::new(4.0, 2.0),
                offset: 0.35,
                density: 1.5,
                kinds: vec![ClutterPropKind::SeamWeeds, ClutterPropKind::MasonryRubble],
            })
            .with_zone(ClutterZone::Disc {
                center: Vec2::new(0.0, 0.0),
                radius: 5.0,
                density: 0.4,
                kinds: vec![
                    ClutterPropKind::HayBale,
                    ClutterPropKind::WickerBasket,
                    ClutterPropKind::ScatteredPebbles,
                ],
            })
            .with_zone(ClutterZone::DeckSegment {
                start: Vec3::new(8.0, 1.4, -4.0),
                end: Vec3::new(18.0, 1.4, -4.0),
                half_width: 1.35,
                count: 8,
                kinds: vec![
                    ClutterPropKind::HoopedBarrel,
                    ClutterPropKind::SupplyCrate,
                    ClutterPropKind::CoiledRope,
                ],
            });

        let a = scatter_clutter(&spec, &terrain, -2.0);
        let b = scatter_clutter(&spec, &terrain, -2.0);
        assert_eq!(a, b);
        assert!(a.instances.len() >= 15);
    }

    #[test]
    fn clutter_script_round_trip_parses_all_zone_types() {
        let script = r#"
            // Coastal village micro-clutter dressing
            scatter_clutter {
                seed 777;
                seam (-16.0, 0.5) -> (-10.0, 0.5) offset 0.30 density 1.6 [SeamWeeds, MasonryRubble, scattered_pebbles];
                disc (-12.5, 4.0) radius 3.5 density 0.5 [HayBale, WickerBasket, IronCauldron, FallenTwigs];
                dock (10.0, 1.35, 14.0) -> (20.0, 1.35, 16.0) width 1.4 count 7 [HoopedBarrel, SupplyCrate, CoiledRope];
                seabed (14.0, 15.0) radius 6.5 depth 0.25..1.50 count 12 [SubmergedPebbles, SubmergedSeaweed];
            }
        "#;

        let parsed = ClutterScatterSpec::from_script(script).expect("script must parse");
        assert_eq!(parsed.seed, 777);
        assert_eq!(parsed.zones.len(), 4);

        let canonical = parsed.to_script();
        let reparsed =
            ClutterScatterSpec::from_script(&canonical).expect("canonical script must reparse");
        assert_eq!(parsed, reparsed);
    }

    #[test]
    fn seabed_shallows_clamps_every_instance_below_water_level() {
        let terrain = test_coastal_terrain();
        let water_level = 1.6;
        let spec = ClutterScatterSpec::new(404).with_zone(ClutterZone::SeabedShallows {
            center: Vec2::new(6.0, 6.0),
            radius: 10.0,
            min_depth: 0.25,
            max_depth: 1.40,
            count: 20,
            kinds: vec![
                ClutterPropKind::SubmergedPebbles,
                ClutterPropKind::SubmergedSeaweed,
            ],
        });

        let out = scatter_clutter(&spec, &terrain, water_level);
        assert_eq!(out.instances.len(), 20);
        for inst in &out.instances {
            let depth = water_level - inst.position.y;
            assert!(
                (0.249..=1.401).contains(&depth),
                "submerged prop y={} must stay in [0.25, 1.40] below water_level={water_level}, got depth={depth}",
                inst.position.y
            );
        }
    }

    #[test]
    fn wall_seam_aligns_props_near_seam_and_grounds_on_terrain() {
        let terrain = test_coastal_terrain();
        let spec = ClutterScatterSpec::new(99).with_zone(ClutterZone::WallSeam {
            start: Vec2::new(-6.0, -3.0),
            end: Vec2::new(6.0, -3.0),
            offset: 0.40,
            density: 1.5,
            kinds: vec![
                ClutterPropKind::SeamWeeds,
                ClutterPropKind::ScatteredPebbles,
            ],
        });

        let out = scatter_clutter(&spec, &terrain, -10.0);
        assert!(!out.instances.is_empty());
        for inst in &out.instances {
            assert!(
                inst.position.x >= -6.05 && inst.position.x <= 6.05,
                "seam x={} out of segment span",
                inst.position.x
            );
            // Seam runs along +X so perpendicular right is +Z (offset = 0.40 ± 0.14).
            let z_err = (inst.position.z - (-3.0 + 0.40)).abs();
            assert!(
                z_err <= 0.16,
                "seam z={} drifted too far from offset seam line (err={z_err})",
                inst.position.z
            );
            let ter_y = terrain.height_at(inst.position.x, inst.position.z);
            assert!((inst.position.y - ter_y).abs() < 1e-4);
        }
    }

    #[test]
    fn mount_in_scene_mounts_all_twelve_prop_kinds_with_multi_part_geometry() {
        let mut scene = Scene3d::default();
        let instances: Vec<ClutterInstance> = ClutterPropKind::ALL
            .iter()
            .enumerate()
            .map(|(i, &kind)| ClutterInstance {
                kind,
                position: Vec3::new(i as f32 * 2.0, 0.0, 0.0),
                yaw: i as f32 * 0.4,
                scale: 1.0,
            })
            .collect();
        let out = ClutterScatterOutput { instances };
        let mounted = out.mount_in_scene(&mut scene);

        assert_eq!(mounted, scene.cubes.len());
        assert!(
            mounted >= ClutterPropKind::ALL.len() * 4,
            "every prop archetype should mount rich multi-part geometry, got {mounted} parts"
        );
        // Verify metallic hoops/iron props and matte natural materials coexist.
        assert!(scene.cubes.iter().any(|c| c.look.metallic > 0.7));
        assert!(scene.cubes.iter().any(|c| c.look.clearcoat > 0.3));
        assert!(scene.cubes.iter().any(|c| c.look.glow > 0.5));
    }
}
