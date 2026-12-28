//! Hollow a solid into a thin-walled shell, optionally opening selected [`Side`]s.

use std::collections::HashMap;

use glam::DVec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, MeshGL64};

use super::solid::number;
use super::topology::Topology;
use super::{Problem, Side};

/// Outward overhang for open faces so boolean subtraction cleanly pierces them.
const LAP: f64 = 1e-3;

/// Compute eigenvalues and orthonormal eigenvectors of a 3×3 symmetric matrix via Jacobi rotations.
fn eigen_sym3(mut a: [[f64; 3]; 3]) -> ([f64; 3], [DVec3; 3]) {
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..16 {
        let mut p = 0;
        let mut q = 1;
        let mut max_off = a[0][1].abs();
        for (i, j) in [(0, 2), (1, 2)] {
            if a[i][j].abs() > max_off {
                max_off = a[i][j].abs();
                p = i;
                q = j;
            }
        }
        if max_off < 1e-15 {
            break;
        }
        let app = a[p][p];
        let aqq = a[q][q];
        let apq = a[p][q];
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;

        a[p][p] = app - t * apq;
        a[q][q] = aqq + t * apq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;

        let r = 3 - p - q;
        let arp = a[r][p];
        let arq = a[r][q];
        a[r][p] = c * arp - s * arq;
        a[p][r] = a[r][p];
        a[r][q] = s * arp + c * arq;
        a[q][r] = a[r][q];

        for row in &mut v {
            let vp = row[p];
            let vq = row[q];
            row[p] = c * vp - s * vq;
            row[q] = s * vp + c * vq;
        }
    }
    let vals = [a[0][0], a[1][1], a[2][2]];
    let vecs = [
        DVec3::new(v[0][0], v[1][0], v[2][0]),
        DVec3::new(v[0][1], v[1][1], v[2][1]),
        DVec3::new(v[0][2], v[1][2], v[2][2]),
    ];
    (vals, vecs)
}

/// Solve the minimum-norm least-squares offset `delta` satisfying `n_i · delta = d_i`
/// across a vertex's deduplicated incident face planes.
fn solve_vertex_offset(planes: &[(DVec3, f64)], max_move: f64) -> DVec3 {
    if planes.is_empty() {
        return DVec3::ZERO;
    }
    let mut m = [[0.0_f64; 3]; 3];
    let mut rhs = DVec3::ZERO;
    for &(n, d) in planes {
        let arr = n.to_array();
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += arr[i] * arr[j];
            }
        }
        rhs += n * d;
    }
    let (vals, vecs) = eigen_sym3(m);
    let max_eig = vals[0].max(vals[1]).max(vals[2]);
    if max_eig <= 1e-12 {
        return DVec3::ZERO;
    }
    let cutoff = max_eig * 1e-3;
    let mut delta = DVec3::ZERO;
    for j in 0..3 {
        if vals[j] > cutoff {
            delta += vecs[j] * (vecs[j].dot(rhs) / vals[j]);
        }
    }
    let len = delta.length();
    if len > max_move {
        delta *= max_move / len;
    }
    delta
}

/// Hollow `there` inward by `thickness`, opening any sides listed in `open`.
pub(super) fn shelled(
    there: &Manifold,
    topology: &Topology,
    step: u32,
    thickness: f64,
    open: &[Side],
) -> Result<Manifold, Problem> {
    if there.is_empty() || !thickness.is_finite() || thickness <= 0.0 {
        return Err(Problem::Nothing);
    }
    if topology.places.is_empty() || topology.corners.is_empty() {
        return Err(Problem::Open);
    }

    // Collect deduplicated incident face planes (unit normal, signed target offset) per vertex.
    let mut vertex_planes: Vec<Vec<(DVec3, f64)>> = vec![Vec::new(); topology.places.len()];
    for (tri_idx, corners) in topology.corners.iter().enumerate() {
        let normal = topology.outs[tri_idx];
        if normal.length_squared() < 0.5 {
            continue;
        }
        let target = if open.contains(&topology.sides[tri_idx]) {
            LAP
        } else {
            -thickness
        };
        for &v in corners {
            let planes = &mut vertex_planes[v as usize];
            if !planes
                .iter()
                .any(|&(n, d)| n.dot(normal) > 0.9999 && (d - target).abs() < 1e-6)
            {
                planes.push((normal, target));
            }
        }
    }

    let max_move = 4.0 * thickness.max(LAP);
    let cavity_places: Vec<DVec3> = topology
        .places
        .iter()
        .zip(&vertex_planes)
        .map(|(&place, planes)| place + solve_vertex_offset(planes, max_move))
        .collect();

    // Verify positive signed volume and non-inversion before building the cavity Manifold.
    let mut signed_vol6 = 0.0_f64;
    let mut total_orig_area = 0.0_f64;
    let mut flipped_orig_area = 0.0_f64;
    for (tri_idx, &corners) in topology.corners.iter().enumerate() {
        let [a, b, c] = corners.map(|v| cavity_places[v as usize]);
        signed_vol6 += a.dot(b.cross(c));

        let [oa, ob, oc] = corners.map(|v| topology.places[v as usize]);
        let orig_area = (ob - oa).cross(oc - oa).length();
        if orig_area > 1e-10 {
            total_orig_area += orig_area;
            let new_cross = (b - a).cross(c - a);
            if new_cross.dot(topology.outs[tri_idx]) < -1e-12 {
                flipped_orig_area += orig_area;
            }
        }
    }
    if signed_vol6 <= 1e-12
        || total_orig_area <= 1e-12
        || flipped_orig_area > 0.02 * total_orig_area
    {
        return Err(Problem::Nothing);
    }

    // Assign persistent Side IDs for the inner cavity walls owned by `step`.
    let mut part_of: HashMap<Side, u16> = HashMap::new();
    let mut next_part: u16 = 0;
    let mut face_id = Vec::with_capacity(topology.corners.len());
    for &orig_side in &topology.sides {
        let part = *part_of.entry(orig_side).or_insert_with(|| {
            let assigned = next_part;
            next_part = next_part.saturating_add(1).min(0x3fff);
            assigned
        });
        face_id.push(number(Side {
            step,
            part,
            mirrored: false,
        }));
    }

    let mesh = MeshGL64 {
        num_prop: 3,
        vert_properties: cavity_places.iter().flat_map(|p| p.to_array()).collect(),
        tri_verts: topology
            .corners
            .iter()
            .flat_map(|c| c.map(u64::from))
            .collect(),
        face_id,
        ..MeshGL64::default()
    };
    let cavity = Manifold::from_mesh_gl64(&mesh);
    if cavity.status() != Error::NoError {
        return Err(Problem::Open);
    }
    if cavity.is_empty() || cavity.volume() <= 1e-12 {
        return Err(Problem::Nothing);
    }

    let hollowed = there.difference(&cavity);
    if hollowed.status() != Error::NoError {
        return Err(Problem::Open);
    }
    if hollowed.is_empty() || hollowed.volume() <= 1e-12 {
        return Err(Problem::Nothing);
    }
    Ok(hollowed)
}

#[cfg(test)]
mod tests {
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
    fn closed_shell_of_cube_matches_exact_volume() {
        let mut design = Design::new(What::Pull {
            spot: Spot::LYING,
            drawing: Flat::rectangle(2.0, 2.0),
            range: [-1.0, 1.0],
            cuts: false,
        });
        design.add(What::Shell {
            thickness: 0.2,
            open: Vec::new(),
        });
        let built = Bench::default().build(&design, false).unwrap();
        assert_eq!(built.problems, []);
        // 2^3 - 1.6^3 = 8.0 - 4.096 = 3.904.
        close(mesh_volume(&built), 8.0 - 1.6_f64.powi(3), 1e-3);
        assert_eq!(built.form.size(), Vec3::splat(2.0));
    }

    #[test]
    fn open_top_shell_of_cube_matches_exact_volume() {
        let mut design = Design::new(What::Pull {
            spot: Spot::LYING,
            drawing: Flat::rectangle(2.0, 2.0),
            range: [-1.0, 1.0],
            cuts: false,
        });
        let top = Side {
            step: 0,
            part: Side::FRONT,
            mirrored: false,
        };
        design.add(What::Shell {
            thickness: 0.2,
            open: vec![top],
        });
        let built = Bench::default().build(&design, false).unwrap();
        assert_eq!(built.problems, []);
        // 2^3 - 1.6 * 1.6 * 1.8 = 8.0 - 4.608 = 3.392.
        close(mesh_volume(&built), 8.0 - 1.6 * 1.6 * 1.8, 1e-3);
        // Ray straight down the center should now hit the inner floor at y = -0.8 (not top at y = +1.0).
        let touch = built
            .touch(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y)
            .expect("hits inner floor");
        close(f64::from(touch.at.y), -0.8, 1e-3);
    }

    #[test]
    fn excessive_thickness_reports_nothing_problem() {
        let mut design = Design::new(What::Pull {
            spot: Spot::LYING,
            drawing: Flat::rectangle(2.0, 2.0),
            range: [-1.0, 1.0],
            cuts: false,
        });
        let shell_step = design.add(What::Shell {
            thickness: 1.2,
            open: Vec::new(),
        });
        let built = Bench::default().build(&design, false).unwrap();
        assert_eq!(built.problems, vec![(shell_step, Problem::Nothing)]);
    }

    #[test]
    fn double_inverted_thin_rod_reports_nothing_problem() {
        let mut design = Design::new(What::Pull {
            spot: Spot::LYING,
            drawing: Flat::rectangle(0.3, 0.3),
            range: [-2.0, 2.0],
            cuts: false,
        });
        let shell_step = design.add(What::Shell {
            thickness: 0.2,
            open: Vec::new(),
        });
        let built = Bench::default().build(&design, false).unwrap();
        assert_eq!(built.problems, vec![(shell_step, Problem::Nothing)]);
    }
}
