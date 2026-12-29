//! Finds what is near on a surface of many triangles.

use glam::Vec3;

use crate::mesh::{Mesh, PointId, Weights};

/// Triangles at the end of a branch.
const FEW: usize = 6;

struct Branch {
    low: Vec3,
    high: Vec3,
    /// The two branches from here, or the triangles of the last one.
    parts: Result<[usize; 2], std::ops::Range<usize>>,
}

/// The triangles of a mesh, sorted by where they are.
pub(crate) struct Surface {
    pub corners: Vec<[PointId; 3]>,
    places: Vec<[Vec3; 3]>,
    branches: Vec<Branch>,
}

/// A place on a surface.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
    /// Which of [`Surface::corners`].
    pub triangle: usize,
    /// How much of each of its corners it is.
    pub shares: Vec3,
    pub at: Vec3,
    pub far: f32,
}

impl Surface {
    /// All faces of `mesh` that `wanted` says yes to.
    pub fn new(mesh: &Mesh, wanted: impl Fn(&crate::mesh::Face) -> bool) -> Self {
        let places = mesh.places();
        let mut all = Vec::new();
        for (_, face) in mesh.faces().filter(|(_, face)| wanted(face)) {
            for corners in mesh.triangles(face) {
                let corners = corners.map(|c| face.corners[c].point);
                all.push((corners, corners.map(|p| places[p.0 as usize])));
            }
        }
        let mut surface = Self {
            corners: Vec::new(),
            places: Vec::new(),
            branches: Vec::new(),
        };
        if !all.is_empty() {
            surface.grow(&mut all, 0);
        }
        (surface.corners, surface.places) = all.into_iter().unzip();
        surface
    }

    fn grow(&mut self, all: &mut [([PointId; 3], [Vec3; 3])], start: usize) -> usize {
        let places = all.iter().flat_map(|(_, places)| places);
        let (low, high) = places.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| {
            (low.min(*at), high.max(*at))
        });
        let index = self.branches.len();
        self.branches.push(Branch {
            low,
            high,
            parts: Err(start..start + all.len()),
        });
        if all.len() > FEW {
            let long = high - low;
            let axis = usize::from(long.y > long.x);
            let axis = if long.z > long[axis] { 2 } else { axis };
            let middle = |places: &[Vec3; 3]| places.iter().map(|at| at[axis]).sum::<f32>();
            let half = all.len() / 2;
            all.select_nth_unstable_by(half, |a, b| middle(&a.1).total_cmp(&middle(&b.1)));
            let (left, right) = all.split_at_mut(half);
            let left = self.grow(left, start);
            let right = self.grow(right, start + half);
            self.branches[index].parts = Ok([left, right]);
        }
        index
    }

    /// The nearest place on it.
    pub fn nearest(&self, at: Vec3) -> Option<Spot> {
        let mut best: Option<Spot> = None;
        let mut next = vec![(0, 0.0)];
        let gap = |branch: &Branch| at.distance_squared(at.clamp(branch.low, branch.high));
        while let Some((index, off)) = next.pop() {
            let limit = best.map_or(f32::INFINITY, |best| best.far * best.far);
            let Some(branch) = self.branches.get(index).filter(|_| off < limit) else {
                continue;
            };
            match &branch.parts {
                Ok(parts) => {
                    let mut parts = parts.map(|part| (part, gap(&self.branches[part])));
                    // The nearer one goes first.
                    parts.sort_by(|a, b| b.1.total_cmp(&a.1));
                    next.extend(parts);
                }
                Err(few) => {
                    for triangle in few.clone() {
                        let shares = nearest_on(at, self.places[triangle]);
                        let spot = self.spot(triangle, shares);
                        let far = spot.distance(at);
                        if best.is_none_or(|best| far < best.far) {
                            best = Some(Spot {
                                triangle,
                                shares,
                                at: spot,
                                far,
                            });
                        }
                    }
                }
            }
        }
        best
    }

    fn spot(&self, triangle: usize, shares: Vec3) -> Vec3 {
        let [a, b, c] = self.places[triangle];
        a * shares.x + b * shares.y + c * shares.z
    }

    /// Whether anything is within `far` along `way`, which is 1 long.
    pub fn meets(&self, from: Vec3, way: Vec3, far: f32) -> bool {
        let mut next = vec![0];
        let over = way.recip();
        while let Some(index) = next.pop() {
            let Some(branch) = self.branches.get(index) else {
                continue;
            };
            let wider = Vec3::splat(1e-5);
            let (low, high) = (branch.low - wider, branch.high + wider);
            let (a, b) = ((low - from) * over, (high - from) * over);
            let enters = a.min(b).max_element().max(0.0);
            if enters > a.max(b).min_element().min(far) {
                continue;
            }
            match &branch.parts {
                Ok(parts) => next.extend(parts),
                Err(few) => {
                    let hit = |at: usize| crosses(self.places[at], from, way, far);
                    if few.clone().any(hit) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// What moves a place on it.
    pub fn weights(&self, mesh: &Mesh, spot: &Spot) -> Weights {
        let corners = self.corners[spot.triangle];
        let parts = corners.iter().zip(spot.shares.to_array());
        let parts = parts.filter_map(|(id, share)| Some((&mesh.point(*id)?.weights, share)));
        Weights::mix(parts)
    }
}

fn crosses([a, b, c]: [Vec3; 3], from: Vec3, way: Vec3, far: f32) -> bool {
    let (ab, ac) = (b - a, c - a);
    let across = way.cross(ac);
    let size = ab.dot(across);
    if size.abs() < 1e-14 {
        return false;
    }
    let off = from - a;
    let u = off.dot(across) / size;
    let up = off.cross(ab);
    let v = way.dot(up) / size;
    let along = ac.dot(up) / size;
    // One that goes right through a corner or an edge meets what is there.
    const RIM: f32 = 1e-3;
    u >= -RIM && v >= -RIM && u + v <= 1.0 + RIM && (0.0..=far).contains(&along)
}

/// How much of each corner the place on a triangle is that is nearest to `at`.
fn nearest_on(at: Vec3, [a, b, c]: [Vec3; 3]) -> Vec3 {
    let (ab, ac) = (b - a, c - a);
    let normal = ab.cross(ac);
    let size = normal.length_squared();
    if size > 1e-20 {
        let off = at - a;
        let z = ab.cross(off).dot(normal) / size;
        let y = off.cross(ac).dot(normal) / size;
        let x = 1.0 - y - z;
        if x >= 0.0 && y >= 0.0 && z >= 0.0 {
            return Vec3::new(x, y, z);
        }
    }
    // Beside it, so it is on one of its edges.
    let edge = |from: Vec3, to: Vec3| {
        let long = (to - from).length_squared().max(1e-20);
        let along = ((at - from).dot(to - from) / long).clamp(0.0, 1.0);
        (along, at.distance_squared(from.lerp(to, along)))
    };
    let edges = [edge(a, b), edge(b, c), edge(c, a)];
    let on = |(along, _): (f32, f32), from: Vec3, to: Vec3| from.lerp(to, along);
    if edges[0].1 <= edges[1].1 && edges[0].1 <= edges[2].1 {
        on(edges[0], Vec3::X, Vec3::Y)
    } else if edges[1].1 <= edges[2].1 {
        on(edges[1], Vec3::Y, Vec3::Z)
    } else {
        on(edges[2], Vec3::Z, Vec3::X)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Corner;
    use crate::rig::BoneId;
    use glam::Vec2;

    /// A sheet of bumps.
    fn sheet() -> Mesh {
        let mut mesh = Mesh::new();
        let mut ids = Vec::new();
        for z in 0..12 {
            for x in 0..12 {
                let (x, z) = (x as f32, z as f32);
                let at = Vec3::new(x, (x * 1.3).sin() * (z * 0.7).cos(), z);
                ids.push(mesh.add_point(at, Weights::of(BoneId(x as u32))));
            }
        }
        for z in 0..11 {
            for x in 0..11 {
                let at = z * 12 + x;
                let corners = [at, at + 12, at + 13, at + 1];
                let corners = corners.map(|c| Corner::new(ids[c], Vec2::ZERO));
                mesh.add_face(corners.into(), 0);
            }
        }
        mesh
    }

    #[test]
    fn the_nearest_is_the_one_that_looking_at_all_finds() {
        let mesh = sheet();
        let surface = Surface::new(&mesh, |_| true);
        assert_eq!(surface.corners.len(), 11 * 11 * 2);
        for n in 0..60 {
            let n = n as f32;
            let at = Vec3::new(
                n * 0.37 - 3.0,
                (n * 0.9).sin() * 3.0,
                (n * 1.7) % 15.0 - 2.0,
            );
            let found = surface.nearest(at).expect("there are some");
            let all = surface.places.iter().map(|places| {
                let shares = nearest_on(at, *places);
                (places[0] * shares.x + places[1] * shares.y + places[2] * shares.z).distance(at)
            });
            let best = all.fold(f32::INFINITY, f32::min);
            assert!(
                (found.far - best).abs() < 1e-5,
                "{at}: {} {best}",
                found.far
            );
        }
    }

    #[test]
    fn a_ray_meets_what_is_in_its_way() {
        let surface = Surface::new(&sheet(), |_| true);
        let from = Vec3::new(5.3, 5.0, 5.2);
        assert!(surface.meets(from, Vec3::NEG_Y, 10.0));
        assert!(!surface.meets(from, Vec3::NEG_Y, 3.0), "it isn't that far");
        assert!(!surface.meets(from, Vec3::Y, 10.0));
        assert!(!surface.meets(Vec3::new(20.0, 5.0, 5.0), Vec3::NEG_Y, 10.0));
    }
}
