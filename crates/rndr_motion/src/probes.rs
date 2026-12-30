//! Local L1 Spherical Harmonics irradiance and specular reflection probes.
//!
//! Provides GPU-free authoring, spherical-harmonic projection, spatial weighting,
//! priority selection, and uniform-buffer packing for up to [`MAX_LOCAL_PROBES`]
//! local probes matching `ProbesUniform` in `probes.wgsl`.

use std::cmp::Reverse;

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Maximum number of local light and reflection probes packed into a single
/// `ProbesUniform` UBO.
#[allow(dead_code)]
pub const MAX_LOCAL_PROBES: usize = 16;

/// Number of `f32` values per packed `LocalProbeGpu` (9 × `vec4<f32>` = 144 bytes):
/// - `0..4`:   `pos_intensity` (`[pos.x, pos.y, pos.z, intensity]`)
/// - `4..8`:   `extents_blend` (`[ext.x, ext.y, ext.z, blend_distance]`)
/// - `8..12`:  `sh0_spec_intensity` (`[sh0.x, sh0.y, sh0.z, specular_intensity]`)
/// - `12..16`: `sh_x_parallax` (`[sh_x.x, sh_x.y, sh_x.z, parallax_flag]`)
/// - `16..20`: `sh_y` (`[sh_y.x, sh_y.y, sh_y.z, 0.0]`)
/// - `20..24`: `sh_z` (`[sh_z.x, sh_z.y, sh_z.z, 0.0]`)
/// - `24..28`: `spec_color` (`[spec_color[0], spec_color[1], spec_color[2], 0.0]`)
/// - `28..32`: `box_min` (`[box_min.x, box_min.y, box_min.z, 0.0]`)
/// - `32..36`: `box_max` (`[box_max.x, box_max.y, box_max.z, 0.0]`)
#[allow(dead_code)]
pub const PROBE_GPU_FLOATS: usize = 36;

/// Total `f32` count of `ProbesUniform`: 4-float header (`[count, 0, 0, 0]`) +
/// [`MAX_LOCAL_PROBES`] × [`PROBE_GPU_FLOATS`] = 580 floats (2320 bytes, 16-byte aligned).
#[allow(dead_code)]
pub const PROBES_UNIFORM_FLOATS: usize = 4 + MAX_LOCAL_PROBES * PROBE_GPU_FLOATS;

/// Minimum blend distance enforced during weighting and GPU packing to avoid
/// division-by-zero discontinuities at the box boundary.
const MIN_BLEND_DISTANCE: f32 = 0.01;

/// Cosine-lobe irradiance convolution weights normalized so a unit constant
/// radiance field produces unit irradiance (`A0 = 1.0`, `A1 = 2/3`).
const SH_COSINE_A0: f64 = 1.0;
const SH_COSINE_A1: f64 = 2.0 / 3.0;

/// Local box-bounded L1 spherical-harmonic irradiance and specular reflection probe.
///
/// Diffuse irradiance is stored directly as cosine-convolved linear RGB L0 + L1
/// bands `[c0, cx, cy, cz]` so runtime evaluation reduces to a single clamped dot
/// product `max(c0 + cx * n.x + cy * n.y + cz * n.z, 0)`. Optional box-projected
/// parallax correction redirects reflection rays against
/// `[position - half_extents, position + half_extents]`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct LightProbe {
    /// World-space probe center.
    pub position: Vec3,
    /// Axis-aligned influence box half-extents in world units.
    pub half_extents: Vec3,
    /// Smooth interior transition margin in world units (clamped `>= 0.01`).
    pub blend_distance: f32,
    /// Selection priority (higher priority wins when probes overlap or exceed [`MAX_LOCAL_PROBES`]).
    pub priority: i32,
    /// Overall diffuse irradiance multiplier (`>= 0.0`).
    pub intensity: f32,
    /// L0 DC + L1 X/Y/Z linear RGB irradiance bands `[c0, cx, cy, cz]` such that
    /// `E(n) = max(c0 + cx * n.x + cy * n.y + cz * n.z, 0)`.
    pub sh_irradiance: [Vec3; 4],
    /// Linear RGB environment reflection color tint.
    pub specular_color: [f32; 3],
    /// Local specular reflection contribution scale (`>= 0.0`).
    pub specular_intensity: f32,
    /// Enables box-projected reflection parallax using
    /// `[position - half_extents, position + half_extents]`.
    pub parallax_correct: bool,
}

impl Default for LightProbe {
    fn default() -> Self {
        Self::sky_ground(
            Vec3::ZERO,
            Vec3::splat(5.0),
            [0.35, 0.40, 0.48],
            [0.14, 0.13, 0.12],
            [0.24, 0.26, 0.29],
        )
    }
}

#[allow(dead_code)]
impl LightProbe {
    /// Creates an outdoor/open-space probe with smooth L0 + L1 vertical hemisphere
    /// irradiance derived from linear RGB `sky_rgb` (`+Y`), `ground_rgb` (`-Y`),
    /// and `horizon_rgb` (equator).
    pub fn sky_ground(
        position: Vec3,
        half_extents: Vec3,
        sky_rgb: [f32; 3],
        ground_rgb: [f32; 3],
        horizon_rgb: [f32; 3],
    ) -> Self {
        let sky = sanitize_rgb(sky_rgb);
        let ground = sanitize_rgb(ground_rgb);
        let horizon = sanitize_rgb(horizon_rgb);

        // Analytical L1 cosine-convolved projection of piecewise-linear sky/horizon/ground:
        // c0 = 0.25 * sky + 0.5 * horizon + 0.25 * ground, cy = (sky - ground) / 3.
        let c0 = sky * 0.25 + horizon * 0.5 + ground * 0.25;
        let cy = (sky - ground) * (1.0 / 3.0);

        Self {
            position,
            half_extents,
            blend_distance: default_blend_distance(half_extents),
            priority: 0,
            intensity: 1.0,
            sh_irradiance: [c0, Vec3::ZERO, cy, Vec3::ZERO],
            specular_color: [1.0, 1.0, 1.0],
            specular_intensity: 0.5,
            parallax_correct: false,
        }
    }

    /// Creates an indoor box-projected reflection and bounce probe from linear RGB
    /// `ceiling_rgb` (`+Y`), `floor_rgb` (`-Y`), and `wall_rgb` (`±X`, `±Z`).
    ///
    /// Enables `parallax_correct` by default so specular reflections project cleanly
    /// onto the room walls, floor, and ceiling.
    pub fn interior_box(
        position: Vec3,
        half_extents: Vec3,
        ceiling_rgb: [f32; 3],
        floor_rgb: [f32; 3],
        wall_rgb: [f32; 3],
    ) -> Self {
        let ceiling = sanitize_rgb(ceiling_rgb);
        let floor = sanitize_rgb(floor_rgb);
        let wall = sanitize_rgb(wall_rgb);

        // Exact 6-face cube L1 cosine-convolved irradiance:
        // c0 = (ceiling + floor + 4 * wall) / 6, cy = (ceiling - floor) / 3.
        let c0 = (ceiling + floor + wall * 4.0) * (1.0 / 6.0);
        let cy = (ceiling - floor) * (1.0 / 3.0);

        Self {
            position,
            half_extents,
            blend_distance: default_blend_distance(half_extents),
            priority: 0,
            intensity: 1.0,
            sh_irradiance: [c0, Vec3::ZERO, cy, Vec3::ZERO],
            specular_color: [1.0, 1.0, 1.0],
            specular_intensity: 1.0,
            parallax_correct: true,
        }
    }

    /// Projects `(direction, linear_radiance)` samples onto L0 + L1 spherical-harmonic
    /// irradiance bands `[c0, cx, cy, cz]` with cosine-lobe weights `A0 = 1.0` and
    /// `A1 = 2/3`.
    ///
    /// Uses exact 4×4 least-squares fitting when the sample directions span 3D
    /// cleanly (so constant and linear radiance fields reproduce without quadrature
    /// bias) and falls back to normalized Monte-Carlo projection for rank-deficient
    /// or single-direction sample sets.
    pub fn from_samples(position: Vec3, half_extents: Vec3, samples: &[(Vec3, Vec3)]) -> Self {
        let mut gram = [[0.0_f64; 4]; 4];
        let mut rhs = [[0.0_f64; 3]; 4];
        let mut count = 0_usize;

        for &(dir, rad) in samples {
            if !dir.is_finite() || !rad.is_finite() {
                continue;
            }
            let Some(unit) = dir.try_normalize() else {
                continue;
            };
            let lin = rad.max(Vec3::ZERO);
            let basis = [1.0_f64, unit.x as f64, unit.y as f64, unit.z as f64];
            let rgb = [lin.x as f64, lin.y as f64, lin.z as f64];

            for r in 0..4 {
                for c in 0..4 {
                    gram[r][c] += basis[r] * basis[c];
                }
                for ch in 0..3 {
                    rhs[r][ch] += basis[r] * rgb[ch];
                }
            }
            count += 1;
        }

        let sh_irradiance = if count == 0 {
            [Vec3::ZERO; 4]
        } else {
            let inv_n = 1.0 / (count as f64);
            for row in &mut gram {
                for entry in row {
                    *entry *= inv_n;
                }
            }
            for row in &mut rhs {
                for entry in row {
                    *entry *= inv_n;
                }
            }

            if count >= 4 {
                if let Some(rad_poly) = solve_4x4_rgb(gram, rhs) {
                    // Convert radiance polynomial `[r0, rx, ry, rz]` to cosine-convolved
                    // irradiance `[A0 * r0, A1 * rx, A1 * ry, A1 * rz]`.
                    let c0 = Vec3::new(
                        (rad_poly[0][0] * SH_COSINE_A0) as f32,
                        (rad_poly[0][1] * SH_COSINE_A0) as f32,
                        (rad_poly[0][2] * SH_COSINE_A0) as f32,
                    )
                    .max(Vec3::ZERO);
                    let cx = Vec3::new(
                        (rad_poly[1][0] * SH_COSINE_A1) as f32,
                        (rad_poly[1][1] * SH_COSINE_A1) as f32,
                        (rad_poly[1][2] * SH_COSINE_A1) as f32,
                    );
                    let cy = Vec3::new(
                        (rad_poly[2][0] * SH_COSINE_A1) as f32,
                        (rad_poly[2][1] * SH_COSINE_A1) as f32,
                        (rad_poly[2][2] * SH_COSINE_A1) as f32,
                    );
                    let cz = Vec3::new(
                        (rad_poly[3][0] * SH_COSINE_A1) as f32,
                        (rad_poly[3][1] * SH_COSINE_A1) as f32,
                        (rad_poly[3][2] * SH_COSINE_A1) as f32,
                    );
                    [c0, cx, cy, cz]
                } else {
                    monte_carlo_sh(rhs)
                }
            } else {
                monte_carlo_sh(rhs)
            }
        };

        Self {
            position,
            half_extents,
            blend_distance: default_blend_distance(half_extents),
            priority: 0,
            intensity: 1.0,
            sh_irradiance,
            specular_color: [1.0, 1.0, 1.0],
            specular_intensity: 1.0,
            parallax_correct: false,
        }
    }
}

/// Evaluates L1 spherical-harmonic irradiance `max(sh[0] + sh[1]*n.x + sh[2]*n.y + sh[3]*n.z, 0)`.
///
/// Matches `lp_eval_sh` in `probes.wgsl` identically.
#[allow(dead_code)]
pub fn eval_sh_l1(sh: &[Vec3; 4], normal: Vec3) -> Vec3 {
    let n = if normal.is_finite() {
        normal.normalize_or_zero()
    } else {
        Vec3::ZERO
    };
    (sh[0] + sh[1] * n.x + sh[2] * n.y + sh[3] * n.z).max(Vec3::ZERO)
}

/// Computes the smooth `[0.0, 1.0]` influence weight of `probe` at `world_pos`.
///
/// Returns `1.0` deep inside `half_extents - blend_distance`, smoothly fades to `0.0`
/// at the influence box boundary via cubic smoothstep, and returns `0.0` outside or
/// for degenerate/non-finite probe bounds. Matches `lp_box_weight` in `probes.wgsl`.
#[allow(dead_code)]
pub fn probe_box_weight(probe: &LightProbe, world_pos: Vec3) -> f32 {
    if !probe.position.is_finite()
        || !probe.half_extents.is_finite()
        || !probe.blend_distance.is_finite()
        || !world_pos.is_finite()
        || probe.half_extents.x <= 0.0
        || probe.half_extents.y <= 0.0
        || probe.half_extents.z <= 0.0
    {
        return 0.0;
    }

    let rel = (world_pos - probe.position).abs();
    let d_in = probe.half_extents - rel;
    if d_in.min_element() <= 0.0 {
        return 0.0;
    }

    let blend = probe.blend_distance.max(MIN_BLEND_DISTANCE);
    let eff_blend = probe
        .half_extents
        .min(Vec3::splat(blend))
        .max(Vec3::splat(1e-4));
    let t = (d_in / eff_blend).clamp(Vec3::ZERO, Vec3::ONE);
    let s = t * t * (Vec3::splat(3.0) - 2.0 * t);
    s.x * s.y * s.z
}

/// Filters valid positive-extent finite probes, sorts deterministically by
/// `(Reverse(priority), distance_sq_to_focus)` (breaking ties by original index),
/// and truncates to [`MAX_LOCAL_PROBES`].
#[allow(dead_code)]
pub(crate) fn choose_probes(probes: &[LightProbe], focus: Vec3) -> Vec<LightProbe> {
    let safe_focus = if focus.is_finite() { focus } else { Vec3::ZERO };
    let mut valid: Vec<(usize, LightProbe)> = probes
        .iter()
        .enumerate()
        .filter(|(_, probe)| is_valid_probe(probe))
        .map(|(idx, &probe)| (idx, probe))
        .collect();

    valid.sort_by(|(idx_a, a), (idx_b, b)| {
        Reverse(a.priority)
            .cmp(&Reverse(b.priority))
            .then_with(|| {
                let da = a.position.distance_squared(safe_focus);
                let db = b.position.distance_squared(safe_focus);
                da.total_cmp(&db)
            })
            .then_with(|| idx_a.cmp(idx_b))
    });
    valid.truncate(MAX_LOCAL_PROBES);
    valid.into_iter().map(|(_, probe)| probe).collect()
}

/// Packs up to [`MAX_LOCAL_PROBES`] probes into a flat `f32` buffer matching
/// `ProbesUniform` in `probes.wgsl`. Always returns exactly [`PROBES_UNIFORM_FLOATS`]
/// floats (580 floats = 2320 bytes).
#[allow(dead_code)]
pub(crate) fn pack_probes(probes: &[LightProbe]) -> Vec<f32> {
    let mut out = vec![0.0_f32; PROBES_UNIFORM_FLOATS];
    let count = probes.len().min(MAX_LOCAL_PROBES);
    out[0] = count as f32;

    for (slot, probe) in probes.iter().take(count).enumerate() {
        let base = 4 + slot * PROBE_GPU_FLOATS;
        let pos = if probe.position.is_finite() {
            probe.position
        } else {
            Vec3::ZERO
        };
        let ext = if probe.half_extents.is_finite() {
            probe.half_extents.max(Vec3::ZERO)
        } else {
            Vec3::ZERO
        };
        let intensity = if probe.intensity.is_finite() {
            probe.intensity.max(0.0)
        } else {
            0.0
        };
        let blend = if probe.blend_distance.is_finite() {
            probe.blend_distance.max(MIN_BLEND_DISTANCE)
        } else {
            MIN_BLEND_DISTANCE
        };
        let spec_intensity = if probe.specular_intensity.is_finite() {
            probe.specular_intensity.max(0.0)
        } else {
            0.0
        };
        let parallax_flag = if probe.parallax_correct { 1.0 } else { 0.0 };
        let sh0 = finite_vec3(probe.sh_irradiance[0]);
        let sh_x = finite_vec3(probe.sh_irradiance[1]);
        let sh_y = finite_vec3(probe.sh_irradiance[2]);
        let sh_z = finite_vec3(probe.sh_irradiance[3]);
        let spec_color = sanitize_rgb(probe.specular_color);
        let box_min = pos - ext;
        let box_max = pos + ext;

        let (vecs, _) = out[base..base + PROBE_GPU_FLOATS].as_chunks_mut::<4>();
        vecs[0] = [pos.x, pos.y, pos.z, intensity];
        vecs[1] = [ext.x, ext.y, ext.z, blend];
        vecs[2] = [sh0.x, sh0.y, sh0.z, spec_intensity];
        vecs[3] = [sh_x.x, sh_x.y, sh_x.z, parallax_flag];
        vecs[4] = [sh_y.x, sh_y.y, sh_y.z, 0.0];
        vecs[5] = [sh_z.x, sh_z.y, sh_z.z, 0.0];
        vecs[6] = [spec_color.x, spec_color.y, spec_color.z, 0.0];
        vecs[7] = [box_min.x, box_min.y, box_min.z, 0.0];
        vecs[8] = [box_max.x, box_max.y, box_max.z, 0.0];
    }

    out
}

fn sanitize_rgb(rgb: [f32; 3]) -> Vec3 {
    Vec3::new(
        if rgb[0].is_finite() {
            rgb[0].max(0.0)
        } else {
            0.0
        },
        if rgb[1].is_finite() {
            rgb[1].max(0.0)
        } else {
            0.0
        },
        if rgb[2].is_finite() {
            rgb[2].max(0.0)
        } else {
            0.0
        },
    )
}

fn finite_vec3(v: Vec3) -> Vec3 {
    if v.is_finite() {
        v
    } else {
        Vec3::ZERO
    }
}

fn default_blend_distance(half_extents: Vec3) -> f32 {
    if !half_extents.is_finite() {
        return 1.0;
    }
    let min_ext = half_extents.min_element().max(0.0);
    (min_ext * 0.25).clamp(MIN_BLEND_DISTANCE, 1.0)
}

fn is_valid_probe(probe: &LightProbe) -> bool {
    probe.position.is_finite()
        && probe.half_extents.is_finite()
        && probe.half_extents.x > 0.0
        && probe.half_extents.y > 0.0
        && probe.half_extents.z > 0.0
        && probe.blend_distance.is_finite()
        && probe.intensity.is_finite()
        && probe.intensity >= 0.0
        && probe.specular_intensity.is_finite()
        && probe.specular_intensity >= 0.0
        && probe.sh_irradiance.iter().all(|v| v.is_finite())
        && probe.specular_color.iter().all(|c| c.is_finite())
}

/// Monte-Carlo L1 SH projection fallback when the sample directions do not form a
/// well-conditioned 3D basis (e.g., 1–3 samples or coplanar directions).
fn monte_carlo_sh(avg_basis_rgb: [[f64; 3]; 4]) -> [Vec3; 4] {
    // On S^2, <L> = avg_basis_rgb[0] and 3 * A1 * <L * d_k> = 2 * avg_basis_rgb[k].
    let l1_scale = 3.0 * SH_COSINE_A1;
    let c0 = Vec3::new(
        (avg_basis_rgb[0][0] * SH_COSINE_A0) as f32,
        (avg_basis_rgb[0][1] * SH_COSINE_A0) as f32,
        (avg_basis_rgb[0][2] * SH_COSINE_A0) as f32,
    )
    .max(Vec3::ZERO);
    let cx = Vec3::new(
        (avg_basis_rgb[1][0] * l1_scale) as f32,
        (avg_basis_rgb[1][1] * l1_scale) as f32,
        (avg_basis_rgb[1][2] * l1_scale) as f32,
    );
    let cy = Vec3::new(
        (avg_basis_rgb[2][0] * l1_scale) as f32,
        (avg_basis_rgb[2][1] * l1_scale) as f32,
        (avg_basis_rgb[2][2] * l1_scale) as f32,
    );
    let cz = Vec3::new(
        (avg_basis_rgb[3][0] * l1_scale) as f32,
        (avg_basis_rgb[3][1] * l1_scale) as f32,
        (avg_basis_rgb[3][2] * l1_scale) as f32,
    );
    [c0, cx, cy, cz]
}

/// Solves `a * x = b` for a 4×4 matrix `a` and 3-channel RGB right-hand side `b`
/// using Gaussian elimination with partial pivoting. Returns `None` if `a` is
/// singular or poorly conditioned.
fn solve_4x4_rgb(mut a: [[f64; 4]; 4], mut b: [[f64; 3]; 4]) -> Option<[[f64; 3]; 4]> {
    for col in 0..4 {
        let mut pivot_row = col;
        let mut pivot_abs = a[col][col].abs();
        for (row, a_row) in a.iter().enumerate().skip(col + 1) {
            let val = a_row[col].abs();
            if val > pivot_abs {
                pivot_abs = val;
                pivot_row = row;
            }
        }
        if pivot_abs < 1e-4 {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            b.swap(col, pivot_row);
        }

        let inv_pivot = 1.0 / a[col][col];
        for entry in &mut a[col][col..4] {
            *entry *= inv_pivot;
        }
        for entry in &mut b[col] {
            *entry *= inv_pivot;
        }

        for row in 0..4 {
            if row == col {
                continue;
            }
            let factor = a[row][col];
            if factor == 0.0 {
                continue;
            }
            for c in col..4 {
                a[row][c] -= factor * a[col][c];
            }
            for ch in 0..3 {
                b[row][ch] -= factor * b[col][ch];
            }
        }
    }

    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn fibonacci_sphere(n: usize) -> Vec<Vec3> {
        let phi = (1.0 + 5.0_f32.sqrt()) * 0.5;
        let golden_angle = TAU * (1.0 - 1.0 / phi);
        (0..n)
            .map(|i| {
                let y = 1.0 - 2.0 * (i as f32 + 0.5) / (n as f32);
                let r = (1.0 - y * y).max(0.0).sqrt();
                let theta = golden_angle * (i as f32);
                Vec3::new(theta.cos() * r, y, theta.sin() * r).normalize()
            })
            .collect()
    }

    #[test]
    fn from_samples_uniform_and_directional_l1_sh_accuracy() {
        let dirs = fibonacci_sphere(128);

        // 1. Constant unit radiance field must evaluate to 1.0 in every direction.
        let uniform_samples: Vec<(Vec3, Vec3)> = dirs.iter().map(|&d| (d, Vec3::ONE)).collect();
        let uniform_probe =
            LightProbe::from_samples(Vec3::ZERO, Vec3::splat(4.0), &uniform_samples);
        for test_dir in [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
            Vec3::new(1.0, 2.0, -3.0).normalize(),
        ] {
            let irr = eval_sh_l1(&uniform_probe.sh_irradiance, test_dir);
            assert!(
                (irr - Vec3::ONE).length() < 1e-4,
                "constant field should evaluate to 1.0 along {test_dir:?}, got {irr:?}"
            );
        }

        // 2. Exact linear radiance field L(w) = 0.5 + 0.5 * dot(w, peak) has analytical
        //    cosine-convolved irradiance E(n) = 0.5 + (1/3) * dot(n, peak).
        let peak_dir = Vec3::new(0.3, 0.8, -0.5).normalize();
        let linear_samples: Vec<(Vec3, Vec3)> = dirs
            .iter()
            .map(|&d| {
                let rad = 0.5 + 0.5 * d.dot(peak_dir);
                (d, Vec3::new(rad, rad * 0.5, rad * 0.25))
            })
            .collect();
        let linear_probe = LightProbe::from_samples(Vec3::ZERO, Vec3::splat(4.0), &linear_samples);
        let at_peak = eval_sh_l1(&linear_probe.sh_irradiance, peak_dir);
        let at_opp = eval_sh_l1(&linear_probe.sh_irradiance, -peak_dir);
        let at_perp = eval_sh_l1(
            &linear_probe.sh_irradiance,
            peak_dir.any_orthonormal_vector(),
        );
        assert!((at_peak.x - (0.5 + 1.0 / 3.0)).abs() < 1e-3);
        assert!((at_perp.x - 0.5).abs() < 1e-3);
        assert!((at_opp.x - (0.5 - 1.0 / 3.0)).abs() < 1e-3);
        assert!(at_peak.x > at_perp.x && at_perp.x > at_opp.x);

        // 3. Single directional sample peaks cleanly along its own direction.
        let single_dir = Vec3::new(0.6, 0.8, 0.0).normalize();
        let single_probe = LightProbe::from_samples(
            Vec3::ZERO,
            Vec3::splat(2.0),
            &[(single_dir, Vec3::new(1.0, 0.5, 0.25))],
        );
        let peak_val = eval_sh_l1(&single_probe.sh_irradiance, single_dir);
        let side_val = eval_sh_l1(&single_probe.sh_irradiance, Vec3::Z);
        let opp_val = eval_sh_l1(&single_probe.sh_irradiance, -single_dir);
        assert!(peak_val.x > side_val.x && side_val.x > opp_val.x);
        assert_eq!(opp_val, Vec3::ZERO);
    }

    #[test]
    fn sky_ground_and_interior_box_vertical_hemisphere_directionality() {
        let sky = LightProbe::sky_ground(
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::splat(10.0),
            [0.2, 0.5, 1.0],  // blue sky
            [0.4, 0.25, 0.1], // warm earth
            [0.6, 0.6, 0.6],  // neutral horizon
        );
        assert!(!sky.parallax_correct);
        let sky_up = eval_sh_l1(&sky.sh_irradiance, Vec3::Y);
        let sky_side = eval_sh_l1(&sky.sh_irradiance, Vec3::X);
        let sky_down = eval_sh_l1(&sky.sh_irradiance, Vec3::NEG_Y);
        // Upward normal receives more blue sky than downward; downward receives more warm red ground.
        assert!(sky_up.z > sky_side.z && sky_side.z > sky_down.z);
        assert!(sky_down.x > sky_side.x && sky_side.x > sky_up.x);
        // Horizontally isotropic across X and Z.
        assert!((sky_side - eval_sh_l1(&sky.sh_irradiance, Vec3::NEG_Z)).length() < 1e-6);

        let room = LightProbe::interior_box(
            Vec3::new(0.0, 1.5, 0.0),
            Vec3::new(4.0, 2.0, 4.0),
            [1.0, 0.95, 0.85],  // bright ceiling
            [0.15, 0.10, 0.08], // dark floor
            [0.4, 0.45, 0.5],   // cool walls
        );
        assert!(room.parallax_correct);
        let room_up = eval_sh_l1(&room.sh_irradiance, Vec3::Y);
        let room_wall = eval_sh_l1(&room.sh_irradiance, Vec3::X);
        let room_down = eval_sh_l1(&room.sh_irradiance, Vec3::NEG_Y);
        assert!(room_up.x > room_wall.x && room_wall.x > room_down.x);
        assert!(room_up.y > room_down.y);
        assert!(room_up.z > room_down.z);
    }

    #[test]
    fn probe_box_weight_inside_fade_and_outside_monotonicity() {
        let probe = LightProbe {
            position: Vec3::new(2.0, 1.0, -3.0),
            half_extents: Vec3::new(5.0, 4.0, 6.0),
            blend_distance: 1.5,
            ..LightProbe::default()
        };

        // Deep inside `half_extents - blend_distance` -> exact 1.0.
        assert_eq!(probe_box_weight(&probe, probe.position), 1.0);
        assert_eq!(
            probe_box_weight(&probe, probe.position + Vec3::new(3.5, 2.5, 4.5)),
            1.0
        );

        // Strictly monotonically decreasing through the blend margin along +X.
        let mut prev = 1.0_f32;
        for step in 1..20 {
            let frac = step as f32 / 20.0;
            let x_off = (5.0 - 1.5) + frac * 1.5;
            let w = probe_box_weight(&probe, probe.position + Vec3::new(x_off, 0.0, 0.0));
            assert!(
                w < prev && w > 0.0,
                "expected strict decrease at frac={frac}: {w} vs {prev}"
            );
            prev = w;
        }

        // Midpoint of blend margin along single axis equals 0.5 for cubic smoothstep.
        let mid_w = probe_box_weight(&probe, probe.position + Vec3::new(5.0 - 0.75, 0.0, 0.0));
        assert!((mid_w - 0.5).abs() < 1e-6);

        // Boundary and outside -> exact 0.0.
        assert_eq!(
            probe_box_weight(&probe, probe.position + Vec3::new(5.0, 0.0, 0.0)),
            0.0
        );
        assert_eq!(
            probe_box_weight(&probe, probe.position + Vec3::new(5.01, 0.0, 0.0)),
            0.0
        );
        assert_eq!(
            probe_box_weight(&probe, probe.position + Vec3::new(0.0, 4.0, 0.0)),
            0.0
        );
        assert_eq!(probe_box_weight(&probe, Vec3::splat(f32::NAN)), 0.0);
    }

    #[test]
    fn choose_probes_filters_invalid_sorts_by_priority_then_distance_and_caps_at_16() {
        let focus = Vec3::new(10.0, 0.0, 0.0);
        let mut probes = Vec::new();

        // Invalid probes that must be filtered out.
        probes.push(LightProbe {
            half_extents: Vec3::new(0.0, 2.0, 2.0),
            priority: 999,
            ..LightProbe::default()
        });
        probes.push(LightProbe {
            position: Vec3::new(f32::NAN, 0.0, 0.0),
            priority: 999,
            ..LightProbe::default()
        });
        probes.push(LightProbe {
            intensity: -1.0,
            priority: 999,
            ..LightProbe::default()
        });

        // 20 valid default-priority probes at varying distances from focus.
        for i in 0..20 {
            probes.push(LightProbe {
                position: Vec3::new(focus.x + (20 - i) as f32, 0.0, 0.0),
                priority: 0,
                ..LightProbe::default()
            });
        }

        // Two high-priority probes placed far from focus.
        let high_far = LightProbe {
            position: Vec3::new(-100.0, 0.0, 0.0),
            priority: 10,
            ..LightProbe::default()
        };
        probes.push(high_far);

        let high_near = LightProbe {
            position: Vec3::new(focus.x + 5.0, 0.0, 0.0),
            priority: 10,
            ..LightProbe::default()
        };
        probes.push(high_near);

        let chosen = choose_probes(&probes, focus);
        assert_eq!(chosen.len(), MAX_LOCAL_PROBES);

        // Priority 10 probes come first, ordered by distance to focus.
        assert_eq!(chosen[0].priority, 10);
        assert_eq!(chosen[0].position, high_near.position);
        assert_eq!(chosen[1].priority, 10);
        assert_eq!(chosen[1].position, high_far.position);

        // Remaining 14 slots are priority 0 in strictly increasing distance from focus.
        let mut prev_dist_sq = -1.0_f32;
        for probe in &chosen[2..] {
            assert_eq!(probe.priority, 0);
            let dist_sq = probe.position.distance_squared(focus);
            assert!(dist_sq > prev_dist_sq);
            prev_dist_sq = dist_sq;
        }
    }

    #[test]
    fn pack_probes_exact_float_count_zero_header_and_slot_layout() {
        assert_eq!(MAX_LOCAL_PROBES, 16);
        assert_eq!(PROBE_GPU_FLOATS, 36);
        assert_eq!(PROBES_UNIFORM_FLOATS, 580);

        // Empty slice -> exact 580 zero floats with count 0.0.
        let empty = pack_probes(&[]);
        assert_eq!(empty.len(), PROBES_UNIFORM_FLOATS);
        assert_eq!(empty[0], 0.0);
        assert!(empty.iter().all(|&v| v == 0.0));

        // Single probe -> exact vec4 layout verification using `as_chunks::<4>()`.
        let probe = LightProbe {
            position: Vec3::new(1.0, 2.0, 3.0),
            half_extents: Vec3::new(4.0, 5.0, 6.0),
            blend_distance: 0.001, // must clamp to >= 0.01
            priority: 3,
            intensity: 1.5,
            sh_irradiance: [
                Vec3::new(0.2, 0.3, 0.4),
                Vec3::new(0.05, -0.05, 0.02),
                Vec3::new(0.1, 0.2, 0.3),
                Vec3::new(-0.01, 0.02, -0.03),
            ],
            specular_color: [0.9, 0.8, 0.7],
            specular_intensity: 0.75,
            parallax_correct: true,
        };
        let buf = pack_probes(&[probe]);
        assert_eq!(buf.len(), PROBES_UNIFORM_FLOATS);
        assert_eq!(&buf[0..4], &[1.0, 0.0, 0.0, 0.0]);

        let (vecs, rem) = buf[4..4 + PROBE_GPU_FLOATS].as_chunks::<4>();
        assert!(rem.is_empty());
        assert_eq!(vecs.len(), 9);
        assert_eq!(vecs[0], [1.0, 2.0, 3.0, 1.5]);
        assert_eq!(vecs[1], [4.0, 5.0, 6.0, 0.01]);
        assert_eq!(vecs[2], [0.2, 0.3, 0.4, 0.75]);
        assert_eq!(vecs[3], [0.05, -0.05, 0.02, 1.0]);
        assert_eq!(vecs[4], [0.1, 0.2, 0.3, 0.0]);
        assert_eq!(vecs[5], [-0.01, 0.02, -0.03, 0.0]);
        assert_eq!(vecs[6], [0.9, 0.8, 0.7, 0.0]);
        assert_eq!(vecs[7], [-3.0, -3.0, -3.0, 0.0]);
        assert_eq!(vecs[8], [5.0, 7.0, 9.0, 0.0]);
    }

    #[test]
    fn light_probe_serde_json_round_trip() {
        let original = LightProbe {
            position: Vec3::new(-2.5, 3.25, 8.0),
            half_extents: Vec3::new(6.0, 3.5, 7.0),
            blend_distance: 0.75,
            priority: -4,
            intensity: 1.25,
            sh_irradiance: [
                Vec3::new(0.4, 0.45, 0.5),
                Vec3::new(0.1, -0.05, 0.0),
                Vec3::new(0.2, 0.25, 0.3),
                Vec3::new(0.0, 0.02, -0.04),
            ],
            specular_color: [1.0, 0.92, 0.85],
            specular_intensity: 0.8,
            parallax_correct: true,
        };
        let json = serde_json::to_string(&original).expect("serialize LightProbe");
        let decoded: LightProbe = serde_json::from_str(&json).expect("deserialize LightProbe");
        assert_eq!(decoded, original);
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn probes_wgsl_parses_and_validates_standalone_and_combined() {
        use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
        use rndr_render::{wgpu, EffectContext, Exporter, GpuEffect, GpuEffects};
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        struct CheckShader(Arc<AtomicBool>);
        impl GpuEffect for CheckShader {
            fn draw(&mut self, cx: &mut EffectContext<'_>) {
                // 1. Validate standalone `probes.wgsl` calling `eval_local_probes`.
                let standalone = concat!(
                    include_str!("probes.wgsl"),
                    r#"
@vertex
fn test_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i), 0.0, 0.0, 1.0);
}

@fragment
fn test_fs() -> @location(0) vec4<f32> {
    let probe = eval_local_probes(
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(0.0, 0.6, 0.8),
        0.35,
        0.9,
    );
    return vec4<f32>(probe.diffuse + probe.specular, probe.weight);
}
"#
                );
                let _ = cx
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("probes-standalone-check"),
                        source: wgpu::ShaderSource::Wgsl(standalone.into()),
                    });

                // 2. Validate concatenation with all viewport WGSL modules for zero identifier
                //    or binding collisions.
                let combined = concat!(
                    include_str!("csm.wgsl"),
                    include_str!("tonemap.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("lamps.wgsl"),
                    include_str!("probes.wgsl"),
                    include_str!("lightmap.wgsl"),
                    include_str!("viewport.wgsl"),
                    include_str!("sky.wgsl"),
                );
                let _ = cx
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("probes-combined-check"),
                        source: wgpu::ShaderSource::Wgsl(combined.into()),
                    });
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let _gpu_guard = crate::test_gpu_lock();
        let mut gpu = match Exporter::new() {
            Ok(gpu) => gpu,
            Err(_) => return,
        };
        let validated = Arc::new(AtomicBool::new(false));
        let mut app = App::new();
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(8.0, 8.0));
        let mut effects = GpuEffects::new();
        effects.insert(1, CheckShader(Arc::clone(&validated)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, 8, 8, 1.0)
            .expect("headless export should succeed");
        assert!(validated.load(Ordering::SeqCst));
    }
}
