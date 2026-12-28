//! Sweep a 2D [`Flat`] profile along a 3D path using rotation-minimizing Bishop frames.

use glam::{DVec2, DVec3, Vec3};
use manifold_rust::manifold::Manifold;

use super::solid::{number, tube};
use super::{Flat, Side};
use crate::form::mesh::{oriented, Detail};
use crate::form::Make;

/// Subdivisions per control-point span for smooth spline sweeps.
const SPLINE_SUBDIV: usize = 10;
/// Subdivisions along a rounded polyline corner when a sharp miter would self-intersect.
const CORNER_SUBDIV: usize = 6;
/// Maximum twist angle (radians) per sweep segment before adding intermediate rings.
const MAX_TWIST_STEP: f64 = 0.08;
/// Maximum subdivisions per straight profile edge when twisting.
const MAX_EDGE_SUBDIV: usize = 8;
/// Hard ceiling on spine stations so extreme twist values cannot exhaust memory.
const MAX_STATIONS: usize = 2048;

/// A sampled station along the 3D sweep spine.
struct Station {
    pos: DVec3,
    /// Unit tangent along the spine at this station.
    tangent: DVec3,
    /// Optional miter plane normal and outgoing tangent for crisp polyline corners.
    miter: Option<(DVec3, DVec3)>,
}

/// An orthonormal right-handed Bishop frame `(right, up, tangent)` with `right × up = tangent`.
#[derive(Clone, Copy)]
struct Frame {
    right: DVec3,
    up: DVec3,
    tangent: DVec3,
}

impl Frame {
    /// Initial frame aligned to `tangent` with `up` as close to world `+Y` as possible.
    fn initial(tangent: DVec3) -> Self {
        let up_hint = if tangent.y.abs() > 0.999 {
            DVec3::NEG_Z * tangent.y.signum()
        } else {
            DVec3::Y
        };
        let up = up_hint.reject_from_normalized(tangent).normalize();
        let right = up.cross(tangent).normalize();
        Self { right, up, tangent }
    }

    /// Parallel-transport this frame to `(next_pos, next_tangent)` using the
    /// double-reflection method (Wang et al., 2008).
    fn transport(self, curr_pos: DVec3, next_pos: DVec3, next_tangent: DVec3) -> Self {
        let v1 = next_pos - curr_pos;
        let c1 = v1.length_squared();
        let right = if c1 > 1e-24 {
            // First reflection across the plane perpendicular to the chord v1.
            let r_l = self.right - v1 * (2.0 / c1 * v1.dot(self.right));
            let t_l = self.tangent - v1 * (2.0 / c1 * v1.dot(self.tangent));
            // Second reflection across the plane perpendicular to (next_tangent - t_l).
            let v2 = next_tangent - t_l;
            let c2 = v2.length_squared();
            if c2 > 1e-24 {
                r_l - v2 * (2.0 / c2 * v2.dot(r_l))
            } else {
                r_l
            }
        } else {
            // Zero chord (in-place tangent turn): single minimal rotation from self.tangent to next_tangent.
            rotate_minimal(self.right, self.tangent, next_tangent)
        };
        let right = right
            .reject_from_normalized(next_tangent)
            .normalize_or_zero();
        let right = if right.length_squared() > 0.5 {
            right
        } else {
            next_tangent.any_orthonormal_vector()
        };
        let up = next_tangent.cross(right).normalize();
        Self {
            right,
            up,
            tangent: next_tangent,
        }
    }
}

/// Minimal-angle rotation mapping unit vector `from` to unit vector `to`, applied to `vec`.
fn rotate_minimal(vec: DVec3, from: DVec3, to: DVec3) -> DVec3 {
    let dot = from.dot(to);
    if dot > 1.0 - 1e-12 {
        return vec;
    }
    let axis = from.cross(to);
    let len = axis.length();
    if len < 1e-12 {
        return -vec;
    }
    let k = axis / len;
    let angle = len.atan2(dot);
    let (sin_a, cos_a) = angle.sin_cos();
    vec * cos_a + k.cross(vec) * sin_a + k * (k.dot(vec) * (1.0 - cos_a))
}

/// Evaluate centripetal Catmull-Rom (`alpha = 0.5`) position and derivative at `u ∈ [0, 1]`.
fn catmull_rom(p0: DVec3, p1: DVec3, p2: DVec3, p3: DVec3, u: f64) -> (DVec3, DVec3) {
    let dt0 = p0.distance(p1).sqrt().max(1e-6);
    let dt1 = p1.distance(p2).sqrt().max(1e-6);
    let dt2 = p2.distance(p3).sqrt().max(1e-6);
    let t0 = 0.0;
    let t1 = dt0;
    let t2 = t1 + dt1;
    let t3 = t2 + dt2;
    let t = t1 + (t2 - t1) * u;

    let inv10 = 1.0 / (t1 - t0);
    let inv21 = 1.0 / (t2 - t1);
    let inv32 = 1.0 / (t3 - t2);
    let inv20 = 1.0 / (t2 - t0);
    let inv31 = 1.0 / (t3 - t1);

    let a1 = p0 * ((t1 - t) * inv10) + p1 * ((t - t0) * inv10);
    let a2 = p1 * ((t2 - t) * inv21) + p2 * ((t - t1) * inv21);
    let a3 = p2 * ((t3 - t) * inv32) + p3 * ((t - t2) * inv32);
    let da1 = (p1 - p0) * inv10;
    let da2 = (p2 - p1) * inv21;
    let da3 = (p3 - p2) * inv32;

    let b1 = a1 * ((t2 - t) * inv20) + a2 * ((t - t0) * inv20);
    let b2 = a2 * ((t3 - t) * inv31) + a3 * ((t - t1) * inv31);
    let db1 = (a2 - a1) * inv20 + da1 * ((t2 - t) * inv20) + da2 * ((t - t0) * inv20);
    let db2 = (a3 - a2) * inv31 + da2 * ((t3 - t) * inv31) + da3 * ((t - t1) * inv31);

    let c = b1 * ((t2 - t) * inv21) + b2 * ((t - t1) * inv21);
    let dc = (b2 - b1) * inv21 + db1 * ((t2 - t) * inv21) + db2 * ((t - t1) * inv21);
    (c, dc)
}

/// Build spine stations along a smooth centripetal Catmull-Rom spline.
fn sample_smooth(pts: &[DVec3], twist: f64) -> Vec<Station> {
    let spans = pts.len() - 1;
    let max_subdiv = (MAX_STATIONS.saturating_sub(1) / spans.max(1)).max(1);
    let twist_steps = (twist.abs() / MAX_TWIST_STEP)
        .min(MAX_STATIONS as f64)
        .ceil() as usize;
    let twist_subdiv = twist_steps.div_ceil(spans.max(1));
    let subdiv = SPLINE_SUBDIV.max(twist_subdiv).min(max_subdiv);
    let mut stations = Vec::with_capacity(spans * subdiv + 1);

    for span in 0..spans {
        let p1 = pts[span];
        let p2 = pts[span + 1];
        let p0 = if span == 0 {
            p1 * 2.0 - p2
        } else {
            pts[span - 1]
        };
        let p3 = if span + 2 == pts.len() {
            p2 * 2.0 - p1
        } else {
            pts[span + 2]
        };
        let end = if span + 1 == spans {
            subdiv
        } else {
            subdiv - 1
        };
        let fallback = (p2 - p1).normalize_or_zero();
        for k in 0..=end {
            let u = k as f64 / subdiv as f64;
            let (pos, deriv) = catmull_rom(p0, p1, p2, p3, u);
            let tangent = deriv.normalize_or(fallback);
            stations.push(Station {
                pos,
                tangent,
                miter: None,
            });
        }
    }
    stations
}

/// Build spine stations along a straight polyline with safe mitered or softly filleted corners.
fn sample_polyline(pts: &[DVec3], profile_radius: f64, twist: f64) -> Vec<Station> {
    let n = pts.len();
    let total_len: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    let seg_dirs: Vec<DVec3> = pts
        .windows(2)
        .map(|w| (w[1] - w[0]).normalize_or_zero())
        .collect();
    let seg_lens: Vec<f64> = pts.windows(2).map(|w| w[0].distance(w[1])).collect();

    // Decide per interior vertex whether to bevel it with a short quadratic fillet or miter it.
    let mut fillet_dist = vec![0.0_f64; n];
    for i in 1..(n - 1) {
        let d_in = seg_dirs[i - 1];
        let d_out = seg_dirs[i];
        let dot = d_in.dot(d_out).clamp(-1.0, 1.0);
        if dot > 1.0 - 1e-6 {
            continue;
        }
        let cos_half = ((1.0 + dot) * 0.5).max(0.0).sqrt();
        let sin_half = ((1.0 - dot) * 0.5).max(0.0).sqrt();
        let miter_shift = if cos_half > 1e-4 {
            profile_radius * (sin_half / cos_half)
        } else {
            f64::INFINITY
        };
        let min_adj = seg_lens[i - 1].min(seg_lens[i]);
        let miter_safe = dot >= -0.05 && miter_shift < 0.45 * min_adj && twist.abs() < 1e-5;
        if !miter_safe {
            let desired = (profile_radius * 1.5).max(0.05 * min_adj);
            fillet_dist[i] = desired.min(0.4 * min_adj);
        }
    }

    let corner_budget = (n.saturating_sub(1)) * (CORNER_SUBDIV + 1) + 2;
    let linear_budget = MAX_STATIONS.saturating_sub(corner_budget);
    let mut linear_used = 0usize;
    let mut stations = Vec::new();
    let mut push_linear = |stations: &mut Vec<Station>, a: DVec3, b: DVec3, dir: DVec3| {
        let len = a.distance(b);
        if len < 1e-9 {
            return;
        }
        let seg_twist = if total_len > 1e-9 {
            twist.abs() * (len / total_len)
        } else {
            0.0
        };
        let steps = (seg_twist / MAX_TWIST_STEP)
            .min(linear_budget as f64)
            .ceil()
            .max(1.0) as usize;
        let remaining = linear_budget.saturating_sub(linear_used);
        let steps = steps.min(remaining.saturating_add(1)).max(1);
        for k in 1..steps {
            let u = k as f64 / steps as f64;
            stations.push(Station {
                pos: a.lerp(b, u),
                tangent: dir,
                miter: None,
            });
            linear_used += 1;
        }
    };

    // Start station.
    stations.push(Station {
        pos: pts[0],
        tangent: seg_dirs[0],
        miter: None,
    });

    for i in 0..(n - 1) {
        let dir = seg_dirs[i];
        let seg_start = pts[i] + dir * fillet_dist[i];
        let seg_end = pts[i + 1] - dir * fillet_dist[i + 1];

        push_linear(&mut stations, seg_start, seg_end, dir);

        if i + 1 == n - 1 {
            // Final endpoint.
            stations.push(Station {
                pos: pts[n - 1],
                tangent: dir,
                miter: None,
            });
        } else if fillet_dist[i + 1] > 0.0 {
            // Short quadratic Bezier corner arc to avoid self-intersection on tight bends.
            let corner = pts[i + 1];
            let next_dir = seg_dirs[i + 1];
            let a = corner - dir * fillet_dist[i + 1];
            let b = corner + next_dir * fillet_dist[i + 1];
            for k in 0..=CORNER_SUBDIV {
                let u = k as f64 / CORNER_SUBDIV as f64;
                let inv = 1.0 - u;
                let pos = a * (inv * inv) + corner * (2.0 * inv * u) + b * (u * u);
                let deriv = (corner - a) * (2.0 * inv) + (b - corner) * (2.0 * u);
                let tangent = deriv.normalize_or(dir);
                stations.push(Station {
                    pos,
                    tangent,
                    miter: None,
                });
            }
        } else {
            // Crisp mitered corner.
            let next_dir = seg_dirs[i + 1];
            let bisector = (dir + next_dir).normalize_or(dir);
            let miter = if dir.dot(next_dir) < 1.0 - 1e-6 {
                Some((bisector, next_dir))
            } else {
                None
            };
            stations.push(Station {
                pos: pts[i + 1],
                tangent: dir,
                miter,
            });
        }
    }

    stations
}

/// Build a closed watertight solid by sweeping `drawing` along `path`.
pub(super) fn swept(
    step: u32,
    drawing: &Flat,
    path: &[Vec3],
    smooth: bool,
    twist: f32,
    scale_end: f32,
) -> Option<Manifold> {
    if path.len() < 2 || !twist.is_finite() || !scale_end.is_finite() || scale_end <= 0.0 {
        return None;
    }

    // Deduplicate degenerate consecutive points and validate finiteness.
    let mut pts: Vec<DVec3> = Vec::with_capacity(path.len());
    for &p in path {
        if !p.is_finite() {
            return None;
        }
        let p = p.as_dvec3();
        if pts.last().is_none_or(|prev| prev.distance(p) >= 1e-7) {
            pts.push(p);
        }
    }
    if pts.len() < 2 {
        return None;
    }

    // Sample 2D cross-section loops (outline + holes) and assign persistent Side IDs.
    let loops = oriented(&drawing.sketch(Make::Standing, 1.0));
    if loops.is_empty() {
        return None;
    }
    let id = |part| {
        number(Side {
            step,
            part,
            mirrored: false,
        })
    };
    let mut before = 0;
    let mut lines: Vec<Vec<DVec2>> = Vec::with_capacity(loops.len());
    let mut sides: Vec<Vec<u64>> = Vec::with_capacity(loops.len());
    let mut max_radius: f64 = 0.0;
    for around in &loops {
        let points = around.points(0.0, Detail::FINE);
        if points.len() < 3 {
            return None;
        }
        let next = points.iter().cycle().skip(1);
        let own = points.iter().zip(next).map(|(a, b)| {
            let index = before + a.corner;
            id(if a.corner == b.corner && points.len() > 1 {
                Side::bend(index)
            } else {
                Side::along(index)
            })
        });
        sides.push(own.collect());
        let line: Vec<DVec2> = points
            .iter()
            .map(|p| {
                let d = p.at.as_dvec2();
                max_radius = max_radius.max(d.length());
                d
            })
            .collect();
        lines.push(line);
        before += around.0.len();
    }

    let twist_f64 = f64::from(twist);
    let scale_end_f64 = f64::from(scale_end);
    let profile_radius = max_radius * scale_end_f64.max(1.0);

    // When twisting, subdivide long straight profile edges so quad diagonals follow the
    // helicoid smoothly instead of creasing inward across wide flat faces.
    if twist_f64.abs() > 1e-4 && max_radius > 1e-6 {
        let target_edge = max_radius * 0.2;
        for (line, side_ids) in lines.iter_mut().zip(sides.iter_mut()) {
            let n = line.len();
            let mut new_line = Vec::with_capacity(n);
            let mut new_sides = Vec::with_capacity(n);
            for i in 0..n {
                let a = line[i];
                let b = line[(i + 1) % n];
                let pieces =
                    ((a.distance(b) / target_edge).ceil() as usize).clamp(1, MAX_EDGE_SUBDIV);
                let side_id = side_ids[i];
                for p in 0..pieces {
                    new_line.push(a.lerp(b, p as f64 / pieces as f64));
                    new_sides.push(side_id);
                }
            }
            *line = new_line;
            *side_ids = new_sides;
        }
    }

    let stations = if smooth && pts.len() >= 3 {
        sample_smooth(&pts, twist_f64)
    } else {
        sample_polyline(&pts, profile_radius, twist_f64)
    };
    if stations.len() < 2 {
        return None;
    }

    // Arc-length parameterization along the sampled spine.
    let mut arc = Vec::with_capacity(stations.len());
    arc.push(0.0_f64);
    for pair in stations.windows(2) {
        let prev = *arc.last().unwrap_or(&0.0);
        arc.push(prev + pair[0].pos.distance(pair[1].pos));
    }
    let total_arc = *arc.last().unwrap_or(&0.0);
    if total_arc < 1e-9 {
        return None;
    }

    // Sweep rings along the spine using double-reflection Bishop frames.
    let mut rings: Vec<Vec<Vec<DVec3>>> = Vec::with_capacity(stations.len());
    let mut frame = Frame::initial(stations[0].tangent);

    for (idx, station) in stations.iter().enumerate() {
        if idx > 0 {
            frame = frame.transport(stations[idx - 1].pos, station.pos, station.tangent);
        }
        let t = arc[idx] / total_arc;
        let angle = twist_f64 * t;
        let scale = 1.0 + (scale_end_f64 - 1.0) * t;
        let (sin_a, cos_a) = angle.sin_cos();
        let right = frame.right * cos_a + frame.up * sin_a;
        let up = -frame.right * sin_a + frame.up * cos_a;

        let ring: Vec<Vec<DVec3>> = lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|p| {
                        let local = right * (p.x * scale) + up * (p.y * scale);
                        if let Some((miter_n, _)) = station.miter {
                            let denom = station.tangent.dot(miter_n);
                            if denom.abs() > 1e-4 {
                                let shift = local.dot(miter_n) / denom;
                                return station.pos + local - station.tangent * shift;
                            }
                        }
                        station.pos + local
                    })
                    .collect()
            })
            .collect();
        rings.push(ring);

        // After emitting a mitered corner ring, advance the frame to the outgoing segment tangent.
        if let Some((_, out_tangent)) = station.miter {
            frame = frame.transport(station.pos, station.pos, out_tangent);
        }
    }

    let ends = [id(Side::BACK), id(Side::FRONT)];
    tube(&rings, &sides, ends, &lines).done()
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};

    use glam::Vec3;

    use super::*;
    use crate::design::{Bench, Design, Spot, What};
    use crate::form::Corner;

    fn close(a: f64, b: f64, tol: f64) {
        assert!(
            (a - b).abs() <= tol,
            "expected {b}, got {a} (diff {})",
            (a - b).abs()
        );
    }

    #[test]
    fn straight_sweep_matches_exact_volume() {
        let rect = Flat::rectangle(2.0, 1.5);
        let path = [Vec3::ZERO, Vec3::new(0.0, 0.0, 4.0)];
        let solid = swept(0, &rect, &path, false, 0.0, 1.0).expect("straight sweep");
        assert!(!solid.is_empty());
        // Cross-section area 2.0 * 1.5 = 3.0, length 4.0 -> volume 12.0.
        close(solid.volume(), 12.0, 1e-4);
    }

    #[test]
    fn straight_sweep_with_hole_matches_hollow_volume() {
        let mut rect = Flat::rectangle(2.0, 2.0);
        rect.holes.push(
            [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]
                .map(Corner::sharp)
                .to_vec(),
        );
        let path = [Vec3::ZERO, Vec3::new(0.0, 3.0, 0.0)];
        let solid = swept(0, &rect, &path, false, 0.0, 1.0).expect("hollow straight sweep");
        // Area (4 - 1) = 3, length 3 -> volume 9.
        close(solid.volume(), 9.0, 1e-4);
    }

    #[test]
    fn smooth_3d_spline_and_twisted_tapered_sweeps_are_watertight() {
        let profile = Flat::round(0.4, 0.4);
        // 3D helical/S-curve path where Frenet frames would flip at inflection points.
        let path: Vec<Vec3> = (0..=8)
            .map(|i| {
                let t = i as f32 / 8.0 * TAU;
                Vec3::new(t.cos() * 1.5, t * 0.6, t.sin() * 1.5)
            })
            .collect();
        let smooth_pipe = swept(0, &profile, &path, true, 0.0, 1.0).expect("smooth 3D sweep");
        assert!(!smooth_pipe.is_empty());
        assert!(smooth_pipe.volume() > 0.5, "vol={}", smooth_pipe.volume());

        // Twisted and tapered rectangular bar along a 3D curve.
        let bar = Flat::rectangle(0.5, 0.25);
        let curve = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.5, 1.0, 0.5),
            Vec3::new(3.0, 0.5, 2.0),
            Vec3::new(4.0, 2.0, 3.0),
        ];
        let twisted = swept(1, &bar, &curve, true, PI, 0.4).expect("twisted tapered sweep");
        assert!(!twisted.is_empty());
        assert!(twisted.volume() > 0.1, "vol={}", twisted.volume());

        // Straight polyline L-elbow with exact miter.
        let elbow_path = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(2.0, 2.0, 0.0),
        ];
        let sq = Flat::rectangle(0.4, 0.4);
        let elbow = swept(2, &sq, &elbow_path, false, 0.0, 1.0).expect("mitered elbow");
        close(elbow.volume(), 0.16 * 4.0, 1e-3);

        // Twisted straight bar (2-point path with twist).
        let twisted_straight = swept(
            3,
            &bar,
            &[Vec3::ZERO, Vec3::new(0.0, 4.0, 0.0)],
            false,
            FRAC_PI_2 * 3.0,
            0.5,
        )
        .expect("twisted straight bar");
        // Frustum-like volume: integral_0^4 A * (1 - 0.5 * t/4)^2 dt = 0.125 * 4 * (1 + 0.5 + 0.25)/3 = 0.29167
        close(twisted_straight.volume(), 0.125 * 4.0 * 1.75 / 3.0, 1e-2);
    }

    #[test]
    fn boolean_cut_sweep_drills_curved_tunnel() {
        let mut design = Design::new(What::Pull {
            spot: Spot::LYING,
            drawing: Flat::rectangle(3.0, 3.0),
            range: [-1.5, 1.5],
            cuts: false,
        });
        let solid_before = Bench::default().build(&design, false).unwrap();
        let vol_before: f64 = solid_before
            .form
            .rough()
            .into_iter()
            .map(|c| {
                let s = solid_before.form.size().as_dvec3();
                let [a, b, d] = c.map(|p| p.as_dvec3() * s);
                a.dot(b.cross(d)) / 6.0
            })
            .sum();
        close(vol_before, 27.0, 1e-3);

        // Curved tunnel entering from -X and exiting through +Z.
        design.add(What::Sweep {
            drawing: Flat::round(0.6, 0.6),
            path: vec![
                Vec3::new(-2.0, 0.0, 0.0),
                Vec3::new(-0.3, 0.2, 0.3),
                Vec3::new(0.0, 0.0, 2.0),
            ],
            smooth: true,
            twist: 0.0,
            scale_end: 1.0,
            cuts: true,
        });
        let built = Bench::default().build(&design, false).unwrap();
        assert_eq!(built.problems, []);
        let vol_after: f64 = built
            .form
            .rough()
            .into_iter()
            .map(|c| {
                let s = built.form.size().as_dvec3();
                let [a, b, d] = c.map(|p| p.as_dvec3() * s);
                a.dot(b.cross(d)) / 6.0
            })
            .sum();
        // Tunnel removes significant material (~ pi * 0.3^2 * ~3.2 ≈ 0.9) cleanly.
        assert!(
            vol_after < vol_before - 0.5 && vol_after > vol_before - 2.0,
            "before={vol_before}, after={vol_after}"
        );
    }

    #[test]
    fn excessive_sweep_twist_is_rejected_and_stations_are_capped() {
        use crate::design::DesignError;

        let design = Design::new(What::Sweep {
            drawing: Flat::rectangle(0.4, 0.4),
            path: vec![Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0)],
            smooth: false,
            twist: 1e9,
            scale_end: 1.0,
            cuts: false,
        });
        assert_eq!(design.check(), Err(DesignError::Size));

        let smooth_design = Design::new(What::Sweep {
            drawing: Flat::rectangle(0.4, 0.4),
            path: vec![
                Vec3::ZERO,
                Vec3::new(0.0, 1.0, 0.5),
                Vec3::new(0.0, 2.0, 0.0),
            ],
            smooth: true,
            twist: -1e9,
            scale_end: 1.0,
            cuts: false,
        });
        assert_eq!(smooth_design.check(), Err(DesignError::Size));

        // Direct station samplers also stay bounded by MAX_STATIONS even on extreme twist.
        let pts = [
            DVec3::ZERO,
            DVec3::new(0.0, 1.0, 0.5),
            DVec3::new(0.0, 2.0, 0.0),
        ];
        assert!(sample_smooth(&pts, 1e9).len() <= MAX_STATIONS);
        assert!(sample_polyline(&pts, 0.2, 1e9).len() <= MAX_STATIONS);
    }
}
