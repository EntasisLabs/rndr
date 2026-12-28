//! Edges with the sharpness taken off.
//!
//! A bevel is something thin that is swept along an edge, and then cut away from the solid
//! or, for an edge that goes inwards, added to it. Across the edge it has a circle that
//! touches both sides, and from there it ends just outside of them.

use std::collections::HashMap;

use glam::{DMat3, DVec2, DVec3};
use manifold_rust::manifold::Manifold;

use super::bench::Problem;
use super::solid::{fill, number, Shell};
use super::topology::{Chain, Topology};
use super::Side;

/// Places on each side between the edge and where the circle touches.
const ALONG: usize = 3;
/// The most a bend turns in one step.
const BEND: f64 = 0.16;
/// Two edges that go on as each other are one when either is shorter than this.
const SHORT: f64 = 1e-4;

/// What to take off and what to add.
#[derive(Default)]
pub(super) struct Bevel {
    pub cuts: Vec<Manifold>,
    pub fills: Vec<Manifold>,
}

/// The way over a side, square to an edge: each place with the way out there.
type Way = Vec<(DVec3, DVec3)>;
/// The edges of a chain, as [`Chain::edges`] has them.
type Edges = Vec<(u32, u8)>;

#[derive(Clone)]
struct Section {
    points: Vec<DVec3>,
    /// The ways out on both sides, where the circle touches.
    outs: [DVec3; 2],
}

/// One end of a chain where another can meet it.
struct End {
    chain: usize,
    /// Whether it is where the chain starts.
    starts: bool,
    vertex: u32,
    /// On past the end.
    beyond: DVec3,
    /// Whether the solid goes on there.
    is_wall: bool,
}

struct Sweep<'a> {
    topology: &'a Topology,
    size: f64,
    round: bool,
    /// How far outside of the sides it ends.
    more: f64,
    steps: usize,
    step: u32,
}

pub(super) fn bevel(
    topology: &Topology,
    chains: &[usize],
    step: u32,
    size: f64,
    round: bool,
) -> Result<Bevel, Problem> {
    let mut sweep = Sweep {
        topology,
        size,
        round,
        more: size * 0.03 + 1e-4,
        steps: 1,
        step,
    };
    if round {
        let all = chains.iter().flat_map(|at| &topology.chains[*at].edges);
        let turn = all.map(|edge| {
            let outs = [edge.0, topology.across(*edge).0].map(|at| topology.outs[at as usize]);
            outs[0].angle_between(outs[1])
        });
        let turn = turn.fold(0.0, f64::max);
        sweep.steps = ((turn / BEND).ceil() as usize).clamp(2, 24);
    }
    sweep.all(chains)
}

impl Sweep<'_> {
    fn all(&self, chains: &[usize]) -> Result<Bevel, Problem> {
        let mut bevel = Bevel::default();
        let mut ends: Vec<End> = Vec::new();
        let mut lines = Vec::new();
        for (at, chain) in chains.iter().enumerate() {
            let own = &self.topology.chains[*chain];
            let (edges, sections) = self.sections(own)?;
            if !own.is_closed {
                for starts in [true, false] {
                    ends.push(self.end(at, starts, &edges, &sections, own.sticks_out));
                }
            }
            lines.push((edges, sections, own));
        }
        for (at, (edges, sections, own)) in lines.iter().enumerate() {
            let mut rings = Vec::new();
            let count = edges.len();
            let between = |before: usize, after: usize| {
                let place = self.topology.places[self.topology.ends(edges[after])[0] as usize];
                let ways = [before, after].map(|at| self.topology.along(edges[at]));
                let square = (ways[0] + ways[1]).normalize_or(ways[0]);
                let moved = [before, after].map(|at| {
                    let way = self.topology.along(edges[at]);
                    slid(&sections[at].points, way, place, square)
                });
                let pairs = moved[0].iter().zip(&moved[1]);
                pairs.map(|(a, b)| (*a + *b) * 0.5).collect::<Vec<DVec3>>()
            };
            if own.is_closed {
                rings.extend((0..count).map(|at| between((at + count - 1) % count, at)));
            } else {
                let own_ends = |starts: bool| {
                    let end = ends.iter().find(|e| e.chain == at && e.starts == starts);
                    end.map(|end| {
                        self.ending(end, &ends, &edges[..], &sections[..], own.sticks_out)
                    })
                };
                rings.extend(own_ends(true));
                rings.extend((1..count).map(|at| between(at - 1, at)));
                rings.extend(own_ends(false));
            }
            let part = at.min(0x3fff) as u16;
            let solid = self
                .tube(&rings, own.is_closed, part)
                .ok_or(Problem::TooLarge)?;
            if own.sticks_out {
                bevel.cuts.push(solid);
            } else {
                bevel.fills.push(solid);
            }
        }
        if self.round {
            bevel.cuts.extend(self.balls(&lines, &ends));
        }
        Ok(bevel)
    }

    /// Its edges without the very short ones, and what is swept at each.
    fn sections(&self, chain: &Chain) -> Result<(Edges, Vec<Section>), Problem> {
        let long = |edge: &(u32, u8)| {
            let [a, b] = self
                .topology
                .ends(*edge)
                .map(|v| self.topology.places[v as usize]);
            a.distance(b) > SHORT
        };
        let edges: Edges = chain.edges.iter().copied().filter(long).collect();
        if edges.is_empty() {
            return Err(Problem::TooLarge);
        }
        let sections: Result<Vec<Section>, Problem> = edges
            .iter()
            .map(|edge| self.section(*edge, chain.sticks_out))
            .collect();
        Ok((edges, sections?))
    }

    /// Go over the solid from the middle of `edge`, on the side that is to its left.
    fn way(&self, edge: (u32, u8)) -> Way {
        let topology = self.topology;
        let [a, b] = topology.ends(edge).map(|v| topology.places[v as usize]);
        let (along, start) = ((b - a).normalize(), (a + b) * 0.5);
        let is_after = |v: u32| (topology.places[v as usize] - start).dot(along) >= 0.0;
        // Only as seen along the edge, where the circle is.
        let across = |out: DVec3| out.reject_from_normalized(along).normalize_or(out);
        let mut way = vec![(start, topology.outs[edge.0 as usize])];
        let mut at = edge;
        let mut far = 0.0;
        for _ in 0..2000 {
            let crossed = (1..3).map(|on| (at.0, (at.1 + on) % 3)).find(|edge| {
                let [a, b] = topology.ends(*edge);
                is_after(a) != is_after(b)
            });
            let Some(crossed) = crossed else {
                break;
            };
            let [a, b] = topology.ends(crossed).map(|v| topology.places[v as usize]);
            let [from, to] = [a, b].map(|at| (at - start).dot(along));
            let place = a.lerp(b, (from / (from - to)).clamp(0.0, 1.0));
            let next = topology.across(crossed);
            let out = topology.outs[at.0 as usize];
            far += way[way.len() - 1].0.distance(place);
            if next.0 == u32::MAX || topology.is_sharp(crossed) {
                way.push((place, across(out)));
                break;
            }
            let bent = (out + topology.outs[next.0 as usize]).normalize_or(out);
            way.push((place, across(bent)));
            // Enough, however flat the two sides are to each other.
            if far > self.size * 12.0 {
                break;
            }
            at = next;
        }
        way
    }

    fn section(&self, edge: (u32, u8), sticks_out: bool) -> Result<Section, Problem> {
        let ways = [self.way(edge), self.way(self.topology.across(edge))];
        let side = if sticks_out { 1.0 } else { -1.0 };
        let long = ways.each_ref().map(length);
        let (touch, middle) = if self.round {
            let middle = |far: f64| {
                let (at, out) = on(&ways[0], far);
                at - out * (side * self.size)
            };
            let apart = |far: f64| nearest(&ways[1], middle(far)).1 - self.size;
            if long[0] == 0.0 || apart(long[0]) < 0.0 {
                return Err(Problem::TooLarge);
            }
            let (mut low, mut high) = (0.0, long[0]);
            for _ in 0..60 {
                let half = (low + high) * 0.5;
                if apart(half) < 0.0 {
                    low = half;
                } else {
                    high = half;
                }
            }
            let (other, _) = nearest(&ways[1], middle(high));
            // Beyond the end of the other side it would touch nothing.
            let (at, out) = on(&ways[1], other);
            let way = (at - middle(high)).normalize_or_zero() * side;
            if way.dot(out) < 0.97 {
                return Err(Problem::TooLarge);
            }
            ([high, other], middle(high))
        } else {
            if long.iter().any(|long| *long < self.size) {
                return Err(Problem::TooLarge);
            }
            ([self.size; 2], DVec3::ZERO)
        };
        let ends = [0, 1].map(|at| on(&ways[at], touch[at]));
        let outside = |at: usize, far: f64| {
            let (place, out) = on(&ways[at], far);
            place + out * (side * self.more)
        };
        let start = ways[0][0].0;
        let outs = [ways[0][0].1, ways[1][0].1];
        // Where both sides, that far out, meet.
        let corner = (outs[0] + outs[1]) / (1.0 + outs[0].dot(outs[1])).max(0.2);
        let mut points = vec![start + corner * (side * self.more)];
        let part = |at: usize, step: usize| outside(at, touch[at] * step as f64 / ALONG as f64);
        points.extend((1..=ALONG).map(|step| part(0, step)));
        if self.round {
            let [a, b] = ends.map(|(at, _)| at - middle);
            points.extend(
                (0..=self.steps)
                    .map(|step| middle + between(a, b, step as f64 / self.steps as f64)),
            );
        } else {
            points.extend(ends.map(|(at, _)| at));
        }
        points.extend((1..=ALONG).rev().map(|step| part(1, step)));
        Ok(Section {
            points,
            outs: ends.map(|(_, out)| out),
        })
    }

    fn end(
        &self,
        chain: usize,
        starts: bool,
        edges: &[(u32, u8)],
        sections: &[Section],
        sticks_out: bool,
    ) -> End {
        let at = if starts { 0 } else { edges.len() - 1 };
        let along = self.topology.along(edges[at]);
        let vertex = self.topology.ends(edges[at])[usize::from(!starts)];
        let beyond = if starts { -along } else { along };
        let [a, b] = self
            .topology
            .ends(edges[at])
            .map(|v| self.topology.places[v as usize]);
        let small = self.size.min(a.distance(b)) * 0.05;
        let outs = sections[at].outs;
        let side = if sticks_out { -1.0 } else { 1.0 };
        let way = (outs[0] + outs[1]).normalize_or_zero() * side;
        let probe = self.topology.places[vertex as usize] + (beyond + way) * small;
        End {
            chain,
            starts,
            vertex,
            beyond,
            is_wall: self.topology.is_in(probe),
        }
    }

    /// What is swept where a chain ends.
    fn ending(
        &self,
        end: &End,
        ends: &[End],
        edges: &[(u32, u8)],
        sections: &[Section],
        sticks_out: bool,
    ) -> Vec<DVec3> {
        let at = if end.starts { 0 } else { edges.len() - 1 };
        let place = self.topology.places[end.vertex as usize];
        let points = &sections[at].points;
        if sticks_out && end.is_wall {
            // At an inner corner two meet halfway.
            let other = ends
                .iter()
                .find(|o| o.chain != end.chain && o.vertex == end.vertex && o.is_wall);
            if let Some(other) = other {
                let square = (end.beyond - other.beyond).normalize_or(end.beyond);
                return slid(points, end.beyond, place, square);
            }
            return slid(points, end.beyond, place, end.beyond);
        }
        let more = match (sticks_out, end.is_wall) {
            // All the way out of the end, also when that is askew.
            (true, _) => self.size * 2.0,
            (false, true) => self.size * 0.5,
            (false, false) => 0.0,
        };
        slid(points, end.beyond, place + end.beyond * more, end.beyond)
    }

    fn side(&self, part: u16) -> u64 {
        number(Side {
            step: self.step,
            part,
            mirrored: false,
        })
    }

    fn tube(&self, rings: &[Vec<DVec3>], is_closed: bool, part: u16) -> Option<Manifold> {
        let mut shell = Shell::default();
        let side = self.side(part);
        let count = rings.first()?.len();
        for ring in rings {
            shell.places.extend(ring);
        }
        let pairs = if is_closed {
            rings.len()
        } else {
            rings.len() - 1
        };
        for ring in 0..pairs {
            let next = (ring + 1) % rings.len();
            for at in 0..count {
                let beside = (at + 1) % count;
                let square = [
                    ring * count + at,
                    ring * count + beside,
                    next * count + beside,
                    next * count + at,
                ];
                shell.square(square.map(|v| v as u64), side);
            }
        }
        if !is_closed {
            // Seen along the way that it goes.
            let ring = &rings[0];
            let way = rings[1]
                .iter()
                .zip(ring)
                .map(|(b, a)| *b - *a)
                .sum::<DVec3>();
            let way = way.normalize_or_zero();
            let across = way.any_orthonormal_vector();
            let up = way.cross(across);
            let flat = ring.iter().map(|at| DVec2::new(at.dot(across), at.dot(up)));
            let mut flat: Vec<DVec2> = flat.collect();
            let area: f64 = (0..count)
                .map(|at| flat[at].perp_dot(flat[(at + 1) % count]))
                .sum();
            let turns = area < 0.0;
            if turns {
                flat.reverse();
            }
            let last = ((rings.len() - 1) * count) as u64;
            for corners in fill(&[flat]) {
                let [a, b, c] = corners.map(|v| if turns { count as u64 - 1 - v } else { v });
                // The squares go from one ring to the next with this one's places in order.
                let [b, c] = if turns { [c, b] } else { [b, c] };
                shell.add([a, c, b], side);
                shell.add([a, b, c].map(|v| v + last), side);
            }
        }
        shell.done()
    }

    /// Where three edges that stick out meet, they go over into a part of a ball.
    fn balls(&self, lines: &[(Edges, Vec<Section>, &Chain)], ends: &[End]) -> Vec<Manifold> {
        let mut meet: HashMap<u32, Vec<&End>> = HashMap::new();
        for end in ends {
            if lines[end.chain].2.sticks_out && !end.is_wall {
                meet.entry(end.vertex).or_default().push(end);
            }
        }
        let mut balls = Vec::new();
        let mut meet: Vec<_> = meet.into_iter().collect();
        meet.sort_unstable_by_key(|(vertex, _)| *vertex);
        for (vertex, own) in meet {
            if own.len() != 3 {
                continue;
            }
            let mut outs: Vec<DVec3> = Vec::new();
            for end in &own {
                let sections = &lines[end.chain].1;
                let at = if end.starts { 0 } else { sections.len() - 1 };
                for out in sections[at].outs {
                    if outs.iter().all(|known| known.dot(out) < 0.999) {
                        outs.push(out);
                    }
                }
            }
            if let [a, b, c] = outs[..] {
                balls.extend(self.ball(self.topology.places[vertex as usize], [a, b, c]));
            }
        }
        balls
    }

    fn ball(&self, corner: DVec3, outs: [DVec3; 3]) -> Option<Manifold> {
        let sides = DMat3::from_cols(outs[0], outs[1], outs[2]).transpose();
        if sides.determinant().abs() < 0.05 {
            return None;
        }
        let steps = self.steps;
        let middle = corner + sides.inverse() * DVec3::splat(-self.size);
        let mut shell = Shell::default();
        let side = self.side(0x3fff);
        // Rows from the first way out to the line between the others.
        let row = |at: usize| at * (at + 1) / 2;
        for at in 0..=steps {
            let share = at as f64 / steps as f64;
            let ends = [1, 2].map(|other| between(outs[0], outs[other], share));
            for on in 0..=at {
                let share = if at == 0 { 0.0 } else { on as f64 / at as f64 };
                let way = between(ends[0], ends[1], share);
                shell.places.push(middle + way * self.size);
            }
        }
        for at in 0..steps {
            for on in 0..=at {
                let [a, b] = [row(at) + on, row(at + 1) + on];
                shell.add([a, b, b + 1].map(|v| v as u64), side);
                if on < at {
                    shell.add([a, b + 1, a + 1].map(|v| v as u64), side);
                }
            }
        }
        let touch = [row(0), row(steps), row(steps) + steps];
        let first = shell.places.len();
        let places = touch.map(|at| shell.places[at]);
        for (at, place) in places.into_iter().enumerate() {
            shell.places.push(place + outs[at] * self.more);
        }
        // Between each two of them, on the edge that they have.
        for other in 0..3 {
            let [a, b] = [outs[(other + 1) % 3], outs[(other + 2) % 3]];
            let far = (self.size + self.more) / (1.0 + a.dot(b)).max(0.05);
            shell.places.push(middle + (a + b) * far);
        }
        let out = sides.inverse() * DVec3::splat(self.more);
        shell.places.push(corner + out);
        let lines: [Vec<usize>; 3] = [
            (0..=steps).map(|on| row(steps) + on).collect(),
            (0..=steps).rev().map(|at| row(at) + at).collect(),
            (0..=steps).map(row).collect(),
        ];
        for (other, line) in lines.iter().enumerate() {
            let [a, b] = [first + (other + 1) % 3, first + (other + 2) % 3];
            let edge = first + 3 + other;
            let mut around = vec![a];
            around.extend(line);
            around.push(b);
            for pair in around.windows(2) {
                shell.add([edge, pair[1], pair[0]].map(|v| v as u64), side);
            }
            // The two flat parts outside that have this edge.
            shell.add([edge, a, first + 6].map(|v| v as u64), side);
            shell.add([edge, first + 6, b].map(|v| v as u64), side);
        }
        shell.done()
    }
}

/// `points` moved along `way` until they are on the flat place through `at`.
fn slid(points: &[DVec3], way: DVec3, at: DVec3, square: DVec3) -> Vec<DVec3> {
    let share = way.dot(square);
    let share = if share.abs() < 0.05 { 0.05 } else { share };
    let all = points.iter();
    all.map(|p| *p + way * ((at - *p).dot(square) / share))
        .collect()
}

fn length(way: &Way) -> f64 {
    way.windows(2).map(|w| w[0].0.distance(w[1].0)).sum()
}

/// The place this far along, and the way out there.
fn on(way: &Way, mut far: f64) -> (DVec3, DVec3) {
    for pair in way.windows(2) {
        let long = pair[0].0.distance(pair[1].0);
        if far <= long && long > 0.0 {
            let share = far / long;
            let out = pair[0].1.lerp(pair[1].1, share);
            return (
                pair[0].0.lerp(pair[1].0, share),
                out.normalize_or(pair[0].1),
            );
        }
        far -= long;
    }
    way[way.len() - 1]
}

/// How far along the place is that is nearest to `at`, and how far away.
fn nearest(way: &Way, at: DVec3) -> (f64, f64) {
    let mut best = (0.0, at.distance(way[0].0));
    let mut before = 0.0;
    for pair in way.windows(2) {
        let (a, b) = (pair[0].0, pair[1].0);
        let long = a.distance(b);
        let share = ((at - a).dot(b - a) / (long * long).max(1e-24)).clamp(0.0, 1.0);
        let far = a.lerp(b, share).distance(at);
        if far < best.1 {
            best = (before + long * share, far);
        }
        before += long;
    }
    best
}

/// From `a` to `b` around 0, in even steps.
fn between(a: DVec3, b: DVec3, share: f64) -> DVec3 {
    let turn = a.angle_between(b);
    if turn < 1e-6 {
        return a.lerp(b, share);
    }
    (a * ((1.0 - share) * turn).sin() + b * (share * turn).sin()) / turn.sin()
}
