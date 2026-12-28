//! The sides and edges of a solid, found from its triangles.

use std::collections::HashMap;

use glam::{DVec3, Vec3};
use manifold_rust::manifold::Manifold;

use super::solid::side;
use super::{EdgeId, Side};
use crate::form::BENDS;

/// A triangle that is less high than this is only a line.
const LINE: f64 = 4e-6;
/// An edge goes on as another when it turns less than this, as a cosine.
const GOES_ON: f64 = 0.82;

/// An edge of a solid with all that it goes on as, to be shown and picked.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeLine {
    /// What a bevel knows it by.
    pub id: EdgeId,
    /// The places along it. The last one of one that goes all the way round is its first.
    pub line: Vec<Vec3>,
    /// The ways out on both sides, for each part of the line.
    pub outs: Vec<[Vec3; 2]>,
    /// Whether it sticks out, and isn't the bottom of a dent.
    pub sticks_out: bool,
}

/// Where a ray meets a solid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    /// The side of it.
    pub side: Side,
    /// The place.
    pub at: Vec3,
    /// The way out there.
    pub out: Vec3,
    /// How far along the ray it is, in lengths of that.
    pub far: f32,
}

/// Edges that go on as each other.
#[derive(Clone, Debug)]
pub(super) struct Chain {
    /// Each as the triangle on its left, and which of the sides of that it is.
    pub edges: Vec<(u32, u8)>,
    pub is_closed: bool,
    pub sticks_out: bool,
}

#[derive(Debug, Default)]
pub(super) struct Topology {
    pub places: Vec<DVec3>,
    pub corners: Vec<[u32; 3]>,
    pub sides: Vec<Side>,
    /// The way out of each triangle.
    pub outs: Vec<DVec3>,
    /// The triangle across each side of a triangle, and which of its sides that is.
    pub beside: Vec<[(u32, u8); 3]>,
    pub chains: Vec<Chain>,
}

impl Topology {
    pub fn of(solid: &Manifold) -> Self {
        let mesh = solid.get_mesh_gl64(-1);
        let count = mesh.num_prop as usize;
        let all = mesh.vert_properties.chunks_exact(count);
        let places: Vec<DVec3> = all.map(|v| DVec3::new(v[0], v[1], v[2])).collect();
        let corners = mesh.tri_verts.as_chunks::<3>().0.iter();
        let corners: Vec<[u32; 3]> = corners.map(|c| c.map(|v| v as u32)).collect();
        let sides = mesh.face_id.iter().map(|id| side(*id)).collect();
        let mut topology = Self {
            places,
            corners,
            sides,
            ..Self::default()
        };
        topology.join();
        topology.face_out();
        topology.chains = topology.find_chains();
        topology
    }

    fn join(&mut self) {
        let mut open: HashMap<[u32; 2], (u32, u8)> = HashMap::new();
        self.beside = vec![[(u32::MAX, 0); 3]; self.corners.len()];
        for (at, c) in self.corners.iter().enumerate() {
            for on in 0..3 {
                let ends = [c[on], c[(on + 1) % 3]];
                let own = (at as u32, on as u8);
                match open.remove(&[ends[1], ends[0]]) {
                    Some(other) => {
                        self.beside[at][on] = other;
                        self.beside[other.0 as usize][usize::from(other.1)] = own;
                    }
                    None => {
                        open.insert(ends, own);
                    }
                }
            }
        }
    }

    fn face_out(&mut self) {
        let mut lines = Vec::new();
        self.outs = Vec::with_capacity(self.corners.len());
        for (at, c) in self.corners.iter().enumerate() {
            let [a, b, c] = c.map(|v| self.places[v as usize]);
            let out = (b - a).cross(c - a);
            let long = [b - a, c - b, a - c].map(DVec3::length);
            let on = (0..3).max_by(|a, b| long[*a].total_cmp(&long[*b]));
            let on = on.unwrap_or(0);
            if out.length() < LINE * long[on] {
                lines.push((at, on));
            }
            self.outs.push(out.normalize_or_zero());
        }
        // Such a one is part of what is along its longest side.
        for _ in 0..3 {
            for (at, on) in &lines {
                let (other, _) = self.beside[*at][*on];
                if other != u32::MAX {
                    self.outs[*at] = self.outs[other as usize];
                }
            }
        }
    }

    pub fn ends(&self, (at, on): (u32, u8)) -> [u32; 2] {
        let c = self.corners[at as usize];
        [c[usize::from(on)], c[(usize::from(on) + 1) % 3]]
    }

    pub fn across(&self, (at, on): (u32, u8)) -> (u32, u8) {
        self.beside[at as usize][usize::from(on)]
    }

    pub fn is_sharp(&self, edge: (u32, u8)) -> bool {
        let (other, _) = self.across(edge);
        other == u32::MAX || self.outs[edge.0 as usize].dot(self.outs[other as usize]) < BENDS
    }

    pub fn along(&self, edge: (u32, u8)) -> DVec3 {
        let [a, b] = self.ends(edge).map(|v| self.places[v as usize]);
        (b - a).normalize_or_zero()
    }

    fn sticks_out(&self, edge: (u32, u8)) -> bool {
        let (other, _) = self.across(edge);
        // Going along it with this triangle on the left, the way out turns right.
        let turn = self.outs[edge.0 as usize].cross(self.outs[other as usize]);
        turn.dot(self.along(edge)) > 0.0
    }

    fn find_chains(&self) -> Vec<Chain> {
        let mut from: HashMap<u32, Vec<(u32, u8)>> = HashMap::new();
        let mut all = Vec::new();
        for at in 0..self.corners.len() as u32 {
            for on in 0..3 {
                let edge = (at, on);
                if self.across(edge).0 != u32::MAX && self.is_sharp(edge) {
                    from.entry(self.ends(edge)[0]).or_default().push(edge);
                    all.push(edge);
                }
            }
        }
        // The one that `edge` goes on as from its end, if both are nearest to straight.
        let best = |edge: (u32, u8)| {
            let along = self.along(edge);
            let back = self.across(edge);
            let next = from.get(&self.ends(edge)[1])?.iter();
            let next = next.filter(|other| **other != back);
            let turn = |other: &(u32, u8)| self.along(*other).dot(along);
            let best = next.max_by(|a, b| turn(a).total_cmp(&turn(b)))?;
            let fits = turn(best) > GOES_ON && self.sticks_out(*best) == self.sticks_out(edge);
            fits.then_some(*best)
        };
        let next = |edge: (u32, u8)| {
            let next = best(edge)?;
            (best(self.across(next)) == Some(self.across(edge))).then_some(next)
        };
        let mut used = std::collections::HashSet::new();
        let mut chains = Vec::new();
        for edge in &all {
            if used.contains(edge) {
                continue;
            }
            // Back to where it starts first.
            let mut first = *edge;
            let mut is_closed = false;
            let mut left = all.len();
            while let Some(before) = next(self.across(first)).map(|e| self.across(e)) {
                if before == *edge || left == 0 {
                    is_closed = true;
                    first = *edge;
                    break;
                }
                first = before;
                left -= 1;
            }
            let mut edges = vec![first];
            while let Some(after) = next(edges[edges.len() - 1]) {
                if after == first || edges.len() > all.len() {
                    break;
                }
                edges.push(after);
            }
            for edge in &edges {
                used.insert(*edge);
                used.insert(self.across(*edge));
            }
            chains.push(Chain {
                sticks_out: self.sticks_out(first),
                edges,
                is_closed,
            });
        }
        chains
    }

    fn between(&self, edge: (u32, u8)) -> [Side; 2] {
        let mut sides = [edge.0, self.across(edge).0].map(|at| self.sides[at as usize]);
        sides.sort_unstable();
        sides
    }

    /// The chain with the edge that `id` is about.
    pub fn find(&self, id: &EdgeId) -> Option<usize> {
        let mut between = id.between;
        between.sort_unstable();
        let place = id.at.as_dvec3();
        let mut best: Option<(usize, f64)> = None;
        for (at, chain) in self.chains.iter().enumerate() {
            for edge in &chain.edges {
                if self.between(*edge) != between {
                    continue;
                }
                let [a, b] = self.ends(*edge).map(|v| self.places[v as usize]);
                let share = (place - a).dot(b - a) / (b - a).length_squared();
                let far = a.lerp(b, share.clamp(0.0, 1.0)).distance_squared(place);
                if best.is_none_or(|(_, best)| far < best) {
                    best = Some((at, far));
                }
            }
        }
        best.map(|(at, _)| at)
    }

    pub fn lines(&self) -> Vec<EdgeLine> {
        let line = |chain: &Chain| {
            let long = |edge: &&(u32, u8)| {
                let [a, b] = self.ends(**edge).map(|v| self.places[v as usize]);
                a.distance_squared(b)
            };
            let longest = chain
                .edges
                .iter()
                .max_by(|a, b| long(a).total_cmp(&long(b)))?;
            let [a, b] = self.ends(*longest).map(|v| self.places[v as usize]);
            let place = |v: u32| self.places[v as usize].as_vec3();
            let mut line = vec![place(self.ends(chain.edges[0])[0])];
            line.extend(chain.edges.iter().map(|edge| place(self.ends(*edge)[1])));
            let outs = chain.edges.iter().map(|edge| {
                [edge.0, self.across(*edge).0].map(|at| self.outs[at as usize].as_vec3())
            });
            Some(EdgeLine {
                id: EdgeId {
                    between: self.between(*longest),
                    at: ((a + b) * 0.5).as_vec3(),
                },
                line,
                outs: outs.collect(),
                sticks_out: chain.sticks_out,
            })
        };
        self.chains.iter().filter_map(line).collect()
    }

    /// Where a ray comes in first.
    pub fn touch(&self, start: Vec3, step: Vec3) -> Option<Touch> {
        let (start, step) = (start.as_dvec3(), step.as_dvec3());
        let all = self.hits(start, step).filter(|(at, _)| {
            // From behind it is on the way out.
            self.outs[*at].dot(step) < 0.0
        });
        let (at, far) = all.min_by(|a, b| a.1.total_cmp(&b.1))?;
        Some(Touch {
            side: self.sides[at],
            at: (start + step * far).as_vec3(),
            out: self.outs[at].as_vec3(),
            far: far as f32,
        })
    }

    /// The triangles that a ray goes through, and how far along.
    fn hits(&self, start: DVec3, step: DVec3) -> impl Iterator<Item = (usize, f64)> + '_ {
        self.corners.iter().enumerate().filter_map(move |(at, c)| {
            let [a, b, c] = c.map(|v| self.places[v as usize]);
            let (ab, ac) = (b - a, c - a);
            let across = step.cross(ac);
            let facing = ab.dot(across);
            if facing.abs() < 1e-18 {
                return None;
            }
            let from = start - a;
            let u = from.dot(across) / facing;
            let up = from.cross(ab);
            let v = step.dot(up) / facing;
            let far = ac.dot(up) / facing;
            (u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9 && far > 0.0).then_some((at, far))
        })
    }

    /// Whether `place` is inside of it.
    pub fn is_in(&self, place: DVec3) -> bool {
        // A way that is along nothing anyone draws.
        let nearest = self
            .hits(place, DVec3::new(0.5377, 0.6841, 0.4929))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        nearest.is_some_and(|(at, _)| self.outs[at].dot(DVec3::new(0.5377, 0.6841, 0.4929)) > 0.0)
    }
}
