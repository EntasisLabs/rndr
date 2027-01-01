//! Sculpt-grade surface reconstruction that keeps high-frequency SDF detail.
//!
//! The legacy path samples an analytic field onto a voxel grid and extracts
//! Surface Nets. That topology is useful as a cage, but voxel aliasing rounds
//! sockets, stair-steps thin carves, and loses muscle separations. This module
//! rebuilds a denser surface from that cage:
//!
//! 1. Dual-contour the sparse grid so sharp Hermite data can sit on cell edges.
//! 2. Newton-project every vertex onto the analytic zero set.
//! 3. Loop-subdivide under a vertex budget, projecting after every level.
//! 4. Mark high-dihedral edges as creases so pinch/crease survive subdivision.
//!
//! Intermediate subdivision levels are discarded, so a hero rebuild stays
//! inside a few hundred megabytes instead of retaining a full multires stack.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::sdf_sculpt::{ExtractedMesh, SdfField, SparseSdfGrid, CHUNK_DIM};

/// Default vertex budget for a sculpt-grade rebuild (`350_000`).
pub const DEFAULT_SCULPT_VERTEX_BUDGET: usize = 350_000;

/// Hard ceiling used when a caller asks for an unbounded rebuild.
pub const MAX_SCULPT_VERTEX_BUDGET: usize = 1_200_000;

/// Configuration for [`build_sculpt_surface`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SculptSurfaceSpec {
    /// Analytic signed distance field that owns the target surface.
    pub field: SdfField,
    /// Cage voxel edge length in world units.
    pub voxel_size: f32,
    /// Narrow-band half-width in voxels.
    pub narrow_band_voxels: f32,
    /// Loop subdivision levels applied after the projected cage.
    pub subdivision_levels: u32,
    /// When `true`, every cage and subdivided vertex is projected onto the SDF.
    pub project_to_sdf: bool,
    /// Dihedral angle in degrees above which an edge is treated as a crease.
    pub crease_angle_deg: f32,
    /// Maximum vertex count retained during subdivision.
    pub max_vertices: usize,
    /// High-frequency mesh displacement amplitude applied after SDF projection.
    pub micro_amplitude: f32,
    /// High-frequency mesh displacement spatial frequency.
    pub micro_frequency: f32,
    /// Fractal octave count for mesh micro-displacement.
    pub micro_octaves: u32,
    /// Deterministic seed for mesh micro-displacement.
    pub micro_seed: u32,
    /// Interlocking chain runs merged after the sculpt surface is extracted.
    pub chain_runs: Vec<ChainRunSpec>,
}

/// One interlocking chain assembled as mesh links rather than voxelized SDF tori.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChainRunSpec {
    /// Polyline the links follow.
    pub points: Vec<Vec3>,
    /// Long-axis radius of each oval link.
    pub link_major: f32,
    /// Short-axis radius of each oval link.
    pub link_minor: f32,
    /// Wire half-width of each link.
    pub wire: f32,
    /// Material slot assigned to every chain triangle.
    pub material_id: u32,
}

impl Default for SculptSurfaceSpec {
    fn default() -> Self {
        Self {
            field: SdfField::new(),
            voxel_size: 0.03,
            narrow_band_voxels: 2.5,
            subdivision_levels: 2,
            project_to_sdf: true,
            crease_angle_deg: 42.0,
            max_vertices: DEFAULT_SCULPT_VERTEX_BUDGET,
            micro_amplitude: 0.0,
            micro_frequency: 18.0,
            micro_octaves: 3,
            micro_seed: 1,
            chain_runs: Vec::new(),
        }
    }
}

/// Builds a sculpt-grade [`ExtractedMesh`] from an analytic [`SdfField`].
pub fn build_sculpt_surface(spec: &SculptSurfaceSpec) -> Result<ExtractedMesh, String> {
    if spec.field.nodes.is_empty() {
        return Err("sculpt surface field contains no primitives".to_string());
    }
    let voxel_size = if spec.voxel_size.is_finite() && spec.voxel_size > 1e-5 {
        spec.voxel_size
    } else {
        0.03
    };
    let budget = spec.max_vertices.clamp(1_024, MAX_SCULPT_VERTEX_BUDGET);
    let grid = SparseSdfGrid::sample_from_field(&spec.field, voxel_size, spec.narrow_band_voxels);
    let mut mesh = extract_dual_contour(&grid, &spec.field);
    if mesh.triangle_count() == 0 {
        return Err("sculpt surface extraction produced zero triangles".to_string());
    }
    if spec.project_to_sdf {
        project_mesh_to_sdf(&mut mesh, &spec.field, voxel_size * 0.35);
    }
    let crease_angle = spec.crease_angle_deg.clamp(8.0, 80.0);
    let mut creases = detect_crease_edges(&mesh, crease_angle);
    for _ in 0..spec.subdivision_levels {
        let next_vertices = estimate_loop_vertex_count(&mesh);
        if next_vertices > budget {
            break;
        }
        let (subdivided, next_creases) = loop_subdivide(&mesh, &creases);
        mesh = subdivided;
        creases = next_creases;
        if spec.project_to_sdf {
            project_mesh_to_sdf(&mut mesh, &spec.field, voxel_size * 0.2);
        }
    }
    if spec.micro_amplitude.abs() > 1e-6 {
        displace_mesh_micro(
            &mut mesh,
            spec.micro_amplitude,
            spec.micro_frequency,
            spec.micro_octaves,
            spec.micro_seed,
        );
        mesh.normals = smooth_normals(&mesh.positions, &mesh.indices);
    } else {
        mesh.normals = analytic_or_smooth_normals(&mesh, &spec.field, voxel_size * 0.2);
    }
    Ok(mesh)
}

/// Builds a triangle mesh of interlocking oval chain links along `points`.
pub fn build_chain_run(
    points: &[Vec3],
    link_major: f32,
    link_minor: f32,
    wire: f32,
) -> ExtractedMesh {
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    if points.len() < 2 {
        return ExtractedMesh {
            positions,
            normals: Vec::new(),
            indices,
        };
    }
    let major = link_major.abs().max(0.004);
    let minor = link_minor.abs().max(0.003);
    let wire = wire.abs().max(0.0015);
    let pitch = (major * 1.55).max(wire * 4.0);
    let mut samples = Vec::new();
    for window in points.windows(2) {
        let a = window[0];
        let b = window[1];
        let delta = b - a;
        let length = delta.length();
        if length < 1e-5 {
            continue;
        }
        let dir = delta / length;
        let steps = (length / pitch).ceil().max(1.0) as usize;
        for step in 0..steps {
            let t = step as f32 / steps as f32;
            samples.push((a + delta * t, dir));
        }
    }
    if let Some(&(last, _)) = points.last().map(|p| (*p, Vec3::Y)).as_ref() {
        let dir = samples.last().map(|(_, d)| *d).unwrap_or(Vec3::Y);
        samples.push((last, dir));
    }
    for (i, (center, dir)) in samples.iter().enumerate() {
        let axis = if i % 2 == 0 {
            *dir
        } else {
            dir.cross(Vec3::Y).normalize_or(dir.cross(Vec3::X))
        };
        append_chain_link(
            &mut positions,
            &mut indices,
            *center,
            axis,
            major,
            minor,
            wire,
        );
    }
    let normals = smooth_normals(&positions, &indices);
    ExtractedMesh {
        positions,
        normals,
        indices,
    }
}

/// Appends `extra` onto `mesh`, keeping both surfaces.
pub fn merge_extracted_meshes(mesh: &mut ExtractedMesh, extra: &ExtractedMesh) {
    let base = mesh.positions.len() as u32;
    mesh.positions.extend_from_slice(&extra.positions);
    mesh.normals.extend_from_slice(&extra.normals);
    mesh.indices
        .extend(extra.indices.iter().map(|index| index + base));
}

fn displace_mesh_micro(
    mesh: &mut ExtractedMesh,
    amplitude: f32,
    frequency: f32,
    octaves: u32,
    seed: u32,
) {
    let normals = if mesh.normals.len() == mesh.positions.len() {
        mesh.normals.clone()
    } else {
        smooth_normals(&mesh.positions, &mesh.indices)
    };
    let displacement = crate::sdf_sculpt::SdfDisplacement {
        kind: crate::sdf_sculpt::SdfNoiseKind::Fbm,
        amplitude,
        frequency,
        octaves,
        seed,
        mask_center: None,
        mask_radius: 0.0, // design-lint: unused spherical mask radius when mask_center is None
        mask_falloff: 0.0,
    };
    for (position, normal) in mesh.positions.iter_mut().zip(normals.iter()) {
        let n = normal.normalize_or(Vec3::Y);
        *position += n * displacement.sample(*position);
    }
}

fn append_chain_link(
    positions: &mut Vec<Vec3>,
    indices: &mut Vec<u32>,
    center: Vec3,
    axis: Vec3,
    major: f32,
    minor: f32,
    wire: f32,
) {
    let n = axis.normalize_or(Vec3::Y);
    let helper = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let tangent = n.cross(helper).normalize_or(Vec3::X);
    let bitangent = n.cross(tangent).normalize_or(Vec3::Z);
    const RINGS: usize = 10;
    const SIDES: usize = 6;
    let base = positions.len() as u32;
    for ring in 0..RINGS {
        let u = ring as f32 / RINGS as f32 * std::f32::consts::TAU;
        let (su, cu) = u.sin_cos();
        let radial = tangent * (cu * major) + bitangent * (su * minor);
        let radial_n = (tangent * (cu / major.max(1e-4)) + bitangent * (su / minor.max(1e-4)))
            .normalize_or(tangent);
        for side in 0..SIDES {
            let v = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            let (sv, cv) = v.sin_cos();
            positions.push(center + radial + (radial_n * cv + n * sv) * wire);
        }
    }
    for ring in 0..RINGS {
        let next = (ring + 1) % RINGS;
        for side in 0..SIDES {
            let next_side = (side + 1) % SIDES;
            let a = base + (ring * SIDES + side) as u32;
            let b = base + (next * SIDES + side) as u32;
            let c = base + (next * SIDES + next_side) as u32;
            let d = base + (ring * SIDES + next_side) as u32;
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
}

/// Newton-projects `point` onto the zero set of `field`.
pub fn project_point_to_sdf(field: &SdfField, mut point: Vec3, eps: f32, iterations: u32) -> Vec3 {
    let h = eps.abs().max(1e-5);
    for _ in 0..iterations.max(1) {
        let distance = field.evaluate(point);
        if !distance.is_finite() {
            break;
        }
        if distance.abs() < 1e-6 {
            break;
        }
        let normal = field.gradient_normal(point, h);
        point -= normal * distance;
    }
    point
}

/// Dual-contours a sparse SDF grid using Hermite edge crossings and a
/// regularized quadratic error function.
pub fn extract_dual_contour(grid: &SparseSdfGrid, field: &SdfField) -> ExtractedMesh {
    const CORNERS: [[i32; 3]; 8] = [
        [0, 0, 0],
        [1, 0, 0],
        [0, 1, 0],
        [1, 1, 0],
        [0, 0, 1],
        [1, 0, 1],
        [0, 1, 1],
        [1, 1, 1],
    ];
    const EDGES: [(usize, usize); 12] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    let voxel = grid.voxel_size();
    let mut cell_to_vertex: HashMap<[i32; 3], u32> = HashMap::new();
    let mut active_cells: Vec<[i32; 3]> = Vec::new();
    let mut positions: Vec<Vec3> = Vec::new();

    for coord in grid.active_chunk_coords() {
        let base_x = coord[0] * CHUNK_DIM as i32;
        let base_y = coord[1] * CHUNK_DIM as i32;
        let base_z = coord[2] * CHUNK_DIM as i32;
        for lz in 0..CHUNK_DIM as i32 {
            let iz = base_z + lz;
            for ly in 0..CHUNK_DIM as i32 {
                let iy = base_y + ly;
                for lx in 0..CHUNK_DIM as i32 {
                    let ix = base_x + lx;
                    let mut values = [0.0_f32; 8];
                    let mut inside = 0_u8;
                    for (ci, offset) in CORNERS.iter().enumerate() {
                        let d = grid.get_voxel(ix + offset[0], iy + offset[1], iz + offset[2]);
                        values[ci] = d;
                        if d < 0.0 {
                            inside |= 1 << ci;
                        }
                    }
                    if inside == 0 || inside == 0xFF {
                        continue;
                    }

                    let mut crossings = Vec::with_capacity(6);
                    let mut normals = Vec::with_capacity(6);
                    let mut mass = Vec3::ZERO;
                    for &(a, b) in &EDGES {
                        let a_in = (inside & (1 << a)) != 0;
                        let b_in = (inside & (1 << b)) != 0;
                        if a_in == b_in {
                            continue;
                        }
                        let va = values[a];
                        let vb = values[b];
                        let denom = va - vb;
                        let t = if denom.abs() > 1e-12 {
                            (va / denom).clamp(0.0, 1.0)
                        } else {
                            0.5
                        };
                        let pa = Vec3::new(
                            (ix + CORNERS[a][0]) as f32,
                            (iy + CORNERS[a][1]) as f32,
                            (iz + CORNERS[a][2]) as f32,
                        ) * voxel;
                        let pb = Vec3::new(
                            (ix + CORNERS[b][0]) as f32,
                            (iy + CORNERS[b][1]) as f32,
                            (iz + CORNERS[b][2]) as f32,
                        ) * voxel;
                        let hit = pa + (pb - pa) * t;
                        let n = field.gradient_normal(hit, voxel * 0.25);
                        crossings.push(hit);
                        normals.push(n);
                        mass += hit;
                    }
                    if crossings.is_empty() {
                        continue;
                    }
                    mass /= crossings.len() as f32;
                    let cell_min = Vec3::new(ix as f32, iy as f32, iz as f32) * voxel;
                    let cell_max = cell_min + Vec3::splat(voxel);
                    let placed = solve_qef(&crossings, &normals, mass).clamp(cell_min, cell_max);
                    let index = positions.len() as u32;
                    positions.push(placed);
                    cell_to_vertex.insert([ix, iy, iz], index);
                    active_cells.push([ix, iy, iz]);
                }
            }
        }
    }

    let mut indices = Vec::with_capacity(active_cells.len() * 6);
    for &[ix, iy, iz] in &active_cells {
        let in0 = grid.get_voxel(ix, iy, iz) < 0.0;
        if in0 != (grid.get_voxel(ix + 1, iy, iz) < 0.0) {
            if let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
                cell_to_vertex.get(&[ix, iy - 1, iz - 1]),
                cell_to_vertex.get(&[ix, iy, iz - 1]),
                cell_to_vertex.get(&[ix, iy, iz]),
                cell_to_vertex.get(&[ix, iy - 1, iz]),
            ) {
                emit_quad(
                    &positions,
                    if in0 { [a, b, c, d] } else { [a, d, c, b] },
                    &mut indices,
                );
            }
        }
        if in0 != (grid.get_voxel(ix, iy + 1, iz) < 0.0) {
            if let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
                cell_to_vertex.get(&[ix - 1, iy, iz - 1]),
                cell_to_vertex.get(&[ix - 1, iy, iz]),
                cell_to_vertex.get(&[ix, iy, iz]),
                cell_to_vertex.get(&[ix, iy, iz - 1]),
            ) {
                emit_quad(
                    &positions,
                    if in0 { [a, b, c, d] } else { [a, d, c, b] },
                    &mut indices,
                );
            }
        }
        if in0 != (grid.get_voxel(ix, iy, iz + 1) < 0.0) {
            if let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
                cell_to_vertex.get(&[ix - 1, iy - 1, iz]),
                cell_to_vertex.get(&[ix, iy - 1, iz]),
                cell_to_vertex.get(&[ix, iy, iz]),
                cell_to_vertex.get(&[ix - 1, iy, iz]),
            ) {
                emit_quad(
                    &positions,
                    if in0 { [a, b, c, d] } else { [a, d, c, b] },
                    &mut indices,
                );
            }
        }
    }

    let normals = analytic_or_smooth_normals(
        &ExtractedMesh {
            positions: positions.clone(),
            normals: Vec::new(),
            indices: indices.clone(),
        },
        field,
        voxel * 0.25,
    );
    ExtractedMesh {
        positions,
        normals,
        indices,
    }
}

fn project_mesh_to_sdf(mesh: &mut ExtractedMesh, field: &SdfField, eps: f32) {
    for position in &mut mesh.positions {
        *position = project_point_to_sdf(field, *position, eps, 6);
    }
}

fn analytic_or_smooth_normals(mesh: &ExtractedMesh, field: &SdfField, eps: f32) -> Vec<Vec3> {
    let smooth = smooth_normals(&mesh.positions, &mesh.indices);
    mesh.positions
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let n = field.gradient_normal(p, eps);
            if n.is_finite() && n.length_squared() > 1e-8 {
                n
            } else {
                smooth.get(i).copied().unwrap_or(Vec3::Y)
            }
        })
        .collect()
}

fn detect_crease_edges(mesh: &ExtractedMesh, angle_deg: f32) -> HashSet<(u32, u32)> {
    let threshold = angle_deg.to_radians().cos();
    let mut edge_faces: HashMap<(u32, u32), Vec<Vec3>> = HashMap::new();
    for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
        let pa = mesh.positions[a as usize];
        let pb = mesh.positions[b as usize];
        let pc = mesh.positions[c as usize];
        let normal = (pb - pa).cross(pc - pa).normalize_or(Vec3::Y);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            edge_faces.entry(edge_key(u, v)).or_default().push(normal);
        }
    }
    let mut creases = HashSet::new();
    for (edge, normals) in edge_faces {
        if normals.len() == 2 && normals[0].dot(normals[1]) < threshold {
            creases.insert(edge);
        }
    }
    creases
}

fn estimate_loop_vertex_count(mesh: &ExtractedMesh) -> usize {
    let mut edges = HashSet::new();
    for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
        edges.insert(edge_key(a, b));
        edges.insert(edge_key(b, c));
        edges.insert(edge_key(c, a));
    }
    mesh.positions.len() + edges.len()
}

fn loop_subdivide(
    mesh: &ExtractedMesh,
    creases: &HashSet<(u32, u32)>,
) -> (ExtractedMesh, HashSet<(u32, u32)>) {
    let vertex_count = mesh.positions.len();
    let mut rings: Vec<Vec<u32>> = vec![Vec::new(); vertex_count];
    let mut edge_faces: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    let mut edge_mid: HashMap<(u32, u32), u32> = HashMap::new();
    let mut odd_positions: Vec<Vec3> = Vec::new();

    for (fi, &[a, b, c]) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        for (u, v, opp) in [(a, b, c), (b, c, a), (c, a, b)] {
            push_unique(&mut rings[u as usize], v);
            push_unique(&mut rings[v as usize], u);
            let key = edge_key(u, v);
            edge_faces.entry(key).or_default().push(opp);
            let _ = fi;
        }
    }

    let mut crease_vertices = vec![false; vertex_count];
    for &(a, b) in creases {
        if (a as usize) < vertex_count {
            crease_vertices[a as usize] = true;
        }
        if (b as usize) < vertex_count {
            crease_vertices[b as usize] = true;
        }
    }

    let mut even_positions = Vec::with_capacity(vertex_count);
    for vi in 0..vertex_count {
        let orig = mesh.positions[vi];
        let ring = &rings[vi];
        let crease_neighbors: Vec<u32> = ring
            .iter()
            .copied()
            .filter(|&n| creases.contains(&edge_key(vi as u32, n)))
            .collect();
        let pos = if crease_vertices[vi] && crease_neighbors.len() == 2 {
            let b0 = mesh.positions[crease_neighbors[0] as usize];
            let b1 = mesh.positions[crease_neighbors[1] as usize];
            orig * 0.75 + (b0 + b1) * 0.125
        } else if ring.is_empty() {
            orig
        } else {
            let k = ring.len() as f32;
            let beta = if ring.len() == 3 {
                3.0 / 16.0
            } else {
                3.0 / (8.0 * k)
            };
            let mut sum = Vec3::ZERO;
            for &ni in ring {
                sum += mesh.positions[ni as usize];
            }
            orig * (1.0 - k * beta) + sum * beta
        };
        even_positions.push(pos);
    }

    for (&key, opps) in &edge_faces {
        let p0 = mesh.positions[key.0 as usize];
        let p1 = mesh.positions[key.1 as usize];
        let pos = if creases.contains(&key) || opps.len() != 2 {
            (p0 + p1) * 0.5
        } else {
            let pc = mesh.positions[opps[0] as usize];
            let pd = mesh.positions[opps[1] as usize];
            (p0 + p1) * 0.375 + (pc + pd) * 0.125
        };
        let odd_idx = (vertex_count + odd_positions.len()) as u32;
        odd_positions.push(pos);
        edge_mid.insert(key, odd_idx);
    }

    let mut positions = even_positions;
    positions.extend(odd_positions);
    let mut indices = Vec::with_capacity(mesh.indices.len() * 4);
    let mut next_creases = HashSet::new();
    for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
        let e_ab = edge_mid[&edge_key(a, b)];
        let e_bc = edge_mid[&edge_key(b, c)];
        let e_ca = edge_mid[&edge_key(c, a)];
        indices.extend_from_slice(&[
            a, e_ab, e_ca, b, e_bc, e_ab, c, e_ca, e_bc, e_ab, e_bc, e_ca,
        ]);
        if creases.contains(&edge_key(a, b)) {
            next_creases.insert(edge_key(a, e_ab));
            next_creases.insert(edge_key(e_ab, b));
        }
        if creases.contains(&edge_key(b, c)) {
            next_creases.insert(edge_key(b, e_bc));
            next_creases.insert(edge_key(e_bc, c));
        }
        if creases.contains(&edge_key(c, a)) {
            next_creases.insert(edge_key(c, e_ca));
            next_creases.insert(edge_key(e_ca, a));
        }
    }

    let normals = smooth_normals(&positions, &indices);
    (
        ExtractedMesh {
            positions,
            normals,
            indices,
        },
        next_creases,
    )
}

fn solve_qef(points: &[Vec3], normals: &[Vec3], mass: Vec3) -> Vec3 {
    let mut ata = [[0.0_f32; 3]; 3];
    let mut atb = [0.0_f32; 3];
    for (p, n) in points.iter().zip(normals.iter()) {
        let n = n.normalize_or(Vec3::Y);
        let d = n.dot(*p);
        ata[0][0] += n.x * n.x;
        ata[0][1] += n.x * n.y;
        ata[0][2] += n.x * n.z;
        ata[1][0] += n.y * n.x;
        ata[1][1] += n.y * n.y;
        ata[1][2] += n.y * n.z;
        ata[2][0] += n.z * n.x;
        ata[2][1] += n.z * n.y;
        ata[2][2] += n.z * n.z;
        atb[0] += n.x * d;
        atb[1] += n.y * d;
        atb[2] += n.z * d;
    }
    // Pull the solution toward the mass point so under-constrained cells stay stable.
    let bias = 0.08;
    ata[0][0] += bias;
    ata[1][1] += bias;
    ata[2][2] += bias;
    atb[0] += bias * mass.x;
    atb[1] += bias * mass.y;
    atb[2] += bias * mass.z;
    solve_3x3(ata, atb).unwrap_or(mass)
}

fn solve_3x3(a: [[f32; 3]; 3], b: [f32; 3]) -> Option<Vec3> {
    let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
        - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    if det.abs() < 1e-10 {
        return None;
    }
    let inv = 1.0 / det;
    let x = (b[0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
        - a[0][1] * (b[1] * a[2][2] - a[1][2] * b[2])
        + a[0][2] * (b[1] * a[2][1] - a[1][1] * b[2]))
        * inv;
    let y = (a[0][0] * (b[1] * a[2][2] - a[1][2] * b[2])
        - b[0] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * b[2] - b[1] * a[2][0]))
        * inv;
    let z = (a[0][0] * (a[1][1] * b[2] - b[1] * a[2][1])
        - a[0][1] * (a[1][0] * b[2] - b[1] * a[2][0])
        + b[0] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]))
        * inv;
    let p = Vec3::new(x, y, z);
    p.is_finite().then_some(p)
}

fn emit_quad(positions: &[Vec3], quad: [u32; 4], indices: &mut Vec<u32>) {
    let [v0, v1, v2, v3] = quad;
    let diag02 = (positions[v0 as usize] - positions[v2 as usize]).length_squared();
    let diag13 = (positions[v1 as usize] - positions[v3 as usize]).length_squared();
    if diag02 <= diag13 {
        indices.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
    } else {
        indices.extend_from_slice(&[v1, v2, v3, v1, v3, v0]);
    }
}

fn smooth_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let mut accum = vec![Vec3::ZERO; positions.len()];
    for &[a, b, c] in indices.as_chunks::<3>().0 {
        let pa = positions[a as usize];
        let pb = positions[b as usize];
        let pc = positions[c as usize];
        let n = (pb - pa).cross(pc - pa);
        accum[a as usize] += n;
        accum[b as usize] += n;
        accum[c as usize] += n;
    }
    accum.into_iter().map(|n| n.normalize_or(Vec3::Y)).collect()
}

fn edge_key(a: u32, b: u32) -> (u32, u32) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

fn push_unique(list: &mut Vec<u32>, value: u32) {
    if !list.contains(&value) {
        list.push(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdf_sculpt::{extract_surface_mesh, SdfBoolOp, SdfPrimitive};

    fn sphere_field() -> SdfField {
        let mut field = SdfField::new();
        field.push(
            SdfBoolOp::Union,
            SdfPrimitive::Sphere {
                center: Vec3::ZERO,
                extent: 0.5,
            },
        );
        field
    }

    #[test]
    fn projected_sphere_beats_raw_voxel_error() {
        let field = sphere_field();
        let voxel = 0.06;
        let grid = SparseSdfGrid::sample_from_field(&field, voxel, 2.5);
        let raw = extract_surface_mesh(&grid, Some(&field));
        let sculpt = build_sculpt_surface(&SculptSurfaceSpec {
            field: field.clone(),
            voxel_size: voxel,
            subdivision_levels: 1,
            ..SculptSurfaceSpec::default()
        })
        .expect("sculpt surface");

        let raw_err = mean_abs_radius_error(&raw, 0.5);
        let sculpt_err = mean_abs_radius_error(&sculpt, 0.5);
        assert!(
            sculpt_err < raw_err * 0.55,
            "projected sculpt error {sculpt_err} should beat voxel error {raw_err}"
        );
        assert!(sculpt.triangle_count() > raw.triangle_count());
    }

    #[test]
    fn subdivision_respects_vertex_budget() {
        let field = sphere_field();
        let sculpt = build_sculpt_surface(&SculptSurfaceSpec {
            field,
            voxel_size: 0.05,
            subdivision_levels: 6,
            max_vertices: 4_000,
            ..SculptSurfaceSpec::default()
        })
        .expect("budgeted sculpt");
        assert!(
            sculpt.vertex_count() <= 4_000,
            "vertex count {} exceeded budget",
            sculpt.vertex_count()
        );
    }

    fn mean_abs_radius_error(mesh: &ExtractedMesh, radius: f32) -> f32 {
        let mut sum = 0.0;
        for p in &mesh.positions {
            sum += (p.length() - radius).abs();
        }
        sum / mesh.positions.len().max(1) as f32
    }
}
