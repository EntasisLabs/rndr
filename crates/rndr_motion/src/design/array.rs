//! Linear and radial pattern arrays of solids.

use glam::DMat3;
use manifold_rust::linalg::{Mat3x4, Vec3 as Place};
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, OpType};

use super::{ArrayKind, Problem};

/// Maximum estimated triangles/vertices permitted from a single array step before
/// rejecting it as [`Problem::TooLarge`]. Prevents chained arrays from exhausting memory.
const MAX_ARRAY_TRIS: usize = 40_000;
const MAX_ARRAY_VERTS: usize = 40_000;

/// Repeat `there` according to `kind` and boolean-union the resulting solid.
pub(super) fn arrayed(there: &Manifold, kind: ArrayKind) -> Result<Manifold, Problem> {
    if there.is_empty() {
        return Err(Problem::Nothing);
    }

    let count = match kind {
        ArrayKind::Linear { count, .. } | ArrayKind::Radial { count, .. } => count,
    };
    if count > 1 {
        let est_tris = there.num_tri().saturating_mul(count as usize);
        let est_verts = there.num_vert().saturating_mul(count as usize);
        if est_tris > MAX_ARRAY_TRIS || est_verts > MAX_ARRAY_VERTS {
            return Err(Problem::TooLarge);
        }
    }

    let copies: Vec<Manifold> = match kind {
        ArrayKind::Linear { step, count } => {
            if count == 0 {
                return Err(Problem::Nothing);
            }
            if count == 1 {
                return Ok(there.clone());
            }
            if !step.is_finite() {
                return Err(Problem::Open);
            }
            let step = step.as_dvec3();
            let mut out = Vec::with_capacity(count as usize);
            out.push(there.clone());
            for i in 1..count {
                let offset = step * f64::from(i);
                out.push(there.translate(Place::new(offset.x, offset.y, offset.z)));
            }
            out
        }
        ArrayKind::Radial {
            origin,
            axis,
            count,
            angle,
        } => {
            if count == 0 {
                return Err(Problem::Nothing);
            }
            if count == 1 {
                return Ok(there.clone());
            }
            if !origin.is_finite() || !axis.is_finite() || !angle.is_finite() {
                return Err(Problem::Open);
            }
            let axis = axis.as_dvec3().normalize_or_zero();
            if axis.length_squared() < 0.5 {
                return Err(Problem::Open);
            }
            let origin = origin.as_dvec3();
            let total = f64::from(angle);
            let full_circle = (total.abs() - std::f64::consts::TAU).abs() < 1e-3;
            let denom = if full_circle {
                f64::from(count)
            } else {
                f64::from(count - 1)
            };
            let step_angle = total / denom;

            let mut out = Vec::with_capacity(count as usize);
            out.push(there.clone());
            for i in 1..count {
                let theta = step_angle * f64::from(i);
                let rot = DMat3::from_axis_angle(axis, theta);
                let trans = origin - rot * origin;
                let mat = Mat3x4::from_cols(
                    Place::new(rot.x_axis.x, rot.x_axis.y, rot.x_axis.z),
                    Place::new(rot.y_axis.x, rot.y_axis.y, rot.y_axis.z),
                    Place::new(rot.z_axis.x, rot.z_axis.y, rot.z_axis.z),
                    Place::new(trans.x, trans.y, trans.z),
                );
                out.push(there.transform(&mat));
            }
            out
        }
    };

    let combined = Manifold::batch_boolean(&copies, OpType::Add);
    if combined.status() != Error::NoError {
        return Err(Problem::Open);
    }
    if combined.is_empty() {
        return Err(Problem::Nothing);
    }
    Ok(combined)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{PI, TAU};

    use glam::Vec3;

    use super::*;
    use crate::design::{Bench, Design, Flat, Spot, What};

    fn mesh_volume(built: &crate::design::Built) -> f64 {
        let size = built.form.size().as_dvec3();
        built
            .form
            .rough()
            .into_iter()
            .map(|c| {
                let [a, b, d] = c.map(|p| p.as_dvec3() * size);
                a.dot(b.cross(d)) / 6.0
            })
            .sum()
    }

    fn close(a: f64, b: f64, tol: f64) {
        assert!(
            (a - b).abs() <= tol,
            "expected {b}, got {a} (diff {})",
            (a - b).abs()
        );
    }

    #[test]
    fn linear_array_disjoint_and_overlapping_volumes() {
        // 1x1x1 cube at origin, repeated 4 times spaced 2.0 apart (disjoint) -> volume = 4.0.
        let mut disjoint = Design::new(What::Pull {
            spot: Spot::LYING,
            drawing: Flat::rectangle(1.0, 1.0),
            range: [-0.5, 0.5],
            cuts: false,
        });
        disjoint.add(What::Array {
            kind: ArrayKind::Linear {
                step: Vec3::new(2.0, 0.0, 0.0),
                count: 4,
            },
        });
        let built = Bench::default().build(&disjoint, false).unwrap();
        assert_eq!(built.problems, []);
        close(mesh_volume(&built), 4.0, 1e-4);

        // Same 1x1x1 cube repeated 4 times spaced 0.5 apart (overlapping) -> spans x in [-0.5, 2.0], width 2.5 -> volume = 2.5.
        let mut fused = Design::new(What::Pull {
            spot: Spot::LYING,
            drawing: Flat::rectangle(1.0, 1.0),
            range: [-0.5, 0.5],
            cuts: false,
        });
        fused.add(What::Array {
            kind: ArrayKind::Linear {
                step: Vec3::new(0.5, 0.0, 0.0),
                count: 4,
            },
        });
        let built = Bench::default().build(&fused, false).unwrap();
        assert_eq!(built.problems, []);
        close(mesh_volume(&built), 2.5, 1e-4);
        assert_eq!(built.form.size(), Vec3::new(2.5, 1.0, 1.0));
    }

    #[test]
    fn radial_array_full_circle_and_partial_arc() {
        // Offset spoke: 0.4 x 0.4 x 1.0 placed at x = 2.0, rotated 6 times around Y over TAU -> 6x volume.
        let spoke_vol = 0.4 * 0.4 * 1.0;
        let mut full = Design::new(What::Pull {
            spot: Spot::facing(Vec3::new(2.0, 0.0, 0.0), Vec3::Y),
            drawing: Flat::rectangle(1.0, 0.4),
            range: [-0.2, 0.2],
            cuts: false,
        });
        full.add(What::Array {
            kind: ArrayKind::Radial {
                origin: Vec3::ZERO,
                axis: Vec3::Y,
                count: 6,
                angle: TAU,
            },
        });
        let built = Bench::default().build(&full, false).unwrap();
        assert_eq!(built.problems, []);
        close(mesh_volume(&built), spoke_vol * 6.0, 1e-3);

        // Partial arc: 3 copies spanning [0, PI] inclusively (at 0, PI/2, PI) -> 3x volume.
        let mut arc = Design::new(What::Pull {
            spot: Spot::facing(Vec3::new(2.0, 0.0, 0.0), Vec3::Y),
            drawing: Flat::rectangle(0.5, 0.5),
            range: [-0.25, 0.25],
            cuts: false,
        });
        arc.add(What::Array {
            kind: ArrayKind::Radial {
                origin: Vec3::ZERO,
                axis: Vec3::Y,
                count: 3,
                angle: PI,
            },
        });
        let built = Bench::default().build(&arc, false).unwrap();
        assert_eq!(built.problems, []);
        close(mesh_volume(&built), 0.125 * 3.0, 1e-3);
        // Copy 0 is at x = +2.0 (range [1.75, 2.25]), copy 2 is at x = -2.0 (range [-2.25, -1.75]) -> X span = 4.5.
        close(f64::from(built.form.size().x), 4.5, 1e-3);
    }

    #[test]
    fn chained_arrays_report_too_large_instead_of_exhausting_memory() {
        let mut design = Design::new(What::Pull {
            spot: Spot::LYING,
            drawing: Flat::rectangle(0.5, 0.5),
            range: [0.0, 0.5],
            cuts: false,
        });
        let s1 = design.add(What::Array {
            kind: ArrayKind::Linear {
                step: Vec3::new(1.0, 0.0, 0.0),
                count: 64,
            },
        });
        let s2 = design.add(What::Array {
            kind: ArrayKind::Linear {
                step: Vec3::new(0.0, 1.0, 0.0),
                count: 64,
            },
        });
        let s3 = design.add(What::Array {
            kind: ArrayKind::Linear {
                step: Vec3::new(0.0, 0.0, 1.0),
                count: 64,
            },
        });
        let built = Bench::default().build(&design, false).unwrap();
        assert!(
            !built.problems.iter().any(|(id, _)| *id == s1),
            "first 64x cube array should build cleanly"
        );
        assert!(
            built.problems.contains(&(s2, Problem::TooLarge)),
            "second chained 64x array should report TooLarge: {:?}",
            built.problems
        );
        assert!(
            built.problems.contains(&(s3, Problem::TooLarge)),
            "third chained 64x array should report TooLarge: {:?}",
            built.problems
        );
    }

    #[test]
    fn boss_drawn_on_arrayed_top_face_stays_on_chosen_copy() {
        let mut design = Design::new(What::Pull {
            spot: Spot::LYING,
            drawing: Flat::rectangle(1.0, 1.0),
            range: [0.0, 0.5],
            cuts: false,
        });
        design.add(What::Array {
            kind: ArrayKind::Linear {
                step: Vec3::new(0.0, 1.0, 0.0),
                count: 3,
            },
        });
        let mut bench = Bench::default();
        let built = bench.build(&design, false).unwrap();
        assert_eq!(built.problems, []);
        let touch = built
            .touch(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y)
            .expect("ray from above should hit top copy at y=2.5");
        assert!((touch.at.y - 2.5).abs() < 1e-4, "touch.at = {}", touch.at);

        let mut spot = Spot::facing(touch.at, touch.out);
        spot.on = Some(touch.side);
        design.add(What::Pull {
            spot,
            drawing: Flat::rectangle(0.4, 0.4),
            range: [0.0, 1.0],
            cuts: false,
        });
        let built = bench.build(&design, false).unwrap();
        assert_eq!(built.problems, []);
        // Total height must now reach y = 3.5 (from 0.0 to 3.5), not stay at 2.5.
        close(f64::from(built.form.size().y), 3.5, 1e-3);
    }
}
