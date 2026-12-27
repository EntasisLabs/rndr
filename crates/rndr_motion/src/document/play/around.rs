//! Where someone who walks can go, and the way around what is in between.

use std::collections::BinaryHeap;

use super::*;

/// How much higher the floor can be in a few steps, and lower, in its heights.
/// Beyond that it is a wall or a ledge.
const CLIMB: f32 = 0.12;
/// How far apart the places are that a way goes through, in half its width. Two
/// that are next to each other can't have a wall between them.
const CELL: f32 = 1.25;
/// How many places are looked at before it goes as near as it knows.
const LOOKS: usize = 1500;

/// A place in the grid that a way goes along: over the floor, and up.
type Cell = [i32; 3];

/// What is in the way of someone this tall and wide.
#[derive(Clone, Copy)]
pub struct Around<'a> {
    pub solids: &'a [Solid],
    pub tall: f32,
    /// Half as wide as it is.
    pub wide: f32,
}

/// A way to somewhere.
#[derive(Clone, Debug, Default)]
pub struct Way {
    /// Where to turn, with the last place first.
    pub stops: Vec<Vec3>,
    /// Whether it gets there, and not only nearer.
    pub arrives: bool,
}

impl<'a> Around<'a> {
    pub fn climb(&self) -> f32 {
        self.tall * CLIMB
    }

    /// The heights between which it is as wide as it is, from its feet.
    pub fn ends(&self) -> [f32; 2] {
        let low = self.climb() + self.wide;
        [low, low.max(self.tall - self.wide)]
    }

    /// What it would stand on at `feet`, or a little higher or lower, or somewhere
    /// below: how high that is, and what.
    pub fn ground(&self, feet: Vec3) -> (f32, Option<&'a Solid>) {
        let from = feet + Vec3::Y * self.climb();
        let mut found = (0.0, None);
        for solid in self.solids {
            let far = from.y - found.0;
            if let Some(met) = solid.meets(from, Vec3::NEG_Y, far) {
                found = (from.y - met, Some(solid));
            }
        }
        found
    }

    /// Whether it can stand there.
    pub fn fits(&self, feet: Vec3) -> bool {
        let ends = self.ends().map(|up| feet.y + up);
        let mut solids = self.solids.iter();
        solids.all(|solid| solid.away_from(feet, ends, self.wide * 0.95).is_none())
    }

    /// The height of the floor a few steps further on, at `to`. `None` when there is
    /// a ledge or a wall.
    fn step(&self, from: Vec3, to: Vec3) -> Option<f32> {
        let to = to.with_y(from.y);
        let (y, _) = self.ground(to);
        ((y - from.y).abs() <= self.climb()).then_some(y)
    }

    /// Where it gets when it goes straight to `to`, over the floor. `None` when
    /// something is in the way, or a ledge.
    pub fn straight(&self, from: Vec3, to: Vec3) -> Option<Vec3> {
        let way = (to - from).with_y(0.0);
        let steps = (way.length() / (self.wide * 0.5)).ceil().max(1.0);
        let mut at = from;
        for step in 1..=steps as u32 {
            let next = from + way * (step as f32 / steps);
            at = next.with_y(self.step(at, next)?);
            if !self.fits(at) {
                return None;
            }
        }
        Some(at)
    }

    /// Whether someone at `to` could be reached from `at`.
    fn is_level(&self, at: Vec3, to: Vec3) -> bool {
        (at.y - to.y).abs() < self.tall * 0.7
    }

    /// A way to `to`, or to somewhere near it.
    pub fn way(&self, from: Vec3, to: Vec3) -> Way {
        if let Some(at) = self.straight(from, to) {
            return Way {
                stops: vec![to.with_y(at.y)],
                arrives: self.is_level(at, to),
            };
        }
        let (mut found, arrives) = self.search(from, to);
        // Leave out the corners that it can walk past.
        let mut stops = Vec::new();
        let mut at = from;
        let mut next = 0;
        while next < found.len() {
            let mut far = 1;
            while next + far < found.len() && self.straight(at, found[next + far]).is_some() {
                next += far;
                far *= 2;
            }
            if far > 1 {
                continue;
            }
            at = found[next];
            stops.push(at);
            next += 1;
        }
        found.clear();
        stops.reverse();
        Way { stops, arrives }
    }

    /// The nearest way over the grid, or else to the place on it that is nearest.
    fn search(&self, from: Vec3, to: Vec3) -> (Vec<Vec3>, bool) {
        let size = self.wide * CELL;
        let high = self.climb();
        let cell = |at: Vec3| -> Cell {
            [at.x / size, at.y / high, at.z / size].map(|part| part.round() as i32)
        };
        let left = |at: Vec3| {
            let off = (to - at).with_y(0.0).abs();
            off.x.max(off.z) + off.x.min(off.z) * 0.41
        };
        let start = cell(from);
        // How each was reached: where it is, from which, and how far that was.
        let mut known: HashMap<Cell, (Vec3, Cell, f32)> = HashMap::new();
        known.insert(start, (from, start, 0.0));
        // Whether it could stand there.
        let mut room: HashMap<Cell, bool> = HashMap::new();
        let mut next = BinaryHeap::new();
        next.push(Next(left(from), start));
        let far = |at: Vec3| at.distance(to);
        let mut best = (far(from), start);
        let mut arrives = false;
        let mut done = HashSet::new();
        while let Some(Next(_, here)) = next.pop() {
            if !done.insert(here) {
                continue;
            }
            let (at, _, went) = known[&here];
            if far(at) < best.0 {
                best = (far(at), here);
            }
            if left(at) < size * 1.5 && self.is_level(at, to) {
                (best, arrives) = ((0.0, here), true);
                break;
            }
            if done.len() > LOOKS {
                break;
            }
            for (x, z) in AROUND {
                let to = Vec3::new((here[0] + x) as f32, 0.0, (here[2] + z) as f32) * size;
                let Some(y) = self.climbs(at, to) else {
                    continue;
                };
                let to = to.with_y(y);
                let there = cell(to);
                let went = went + to.distance(at);
                if known.get(&there).is_some_and(|known| known.2 <= went) {
                    continue;
                }
                if !*room.entry(there).or_insert_with(|| self.fits(to)) {
                    continue;
                }
                known.insert(there, (to, here, went));
                next.push(Next(went + left(to), there));
            }
        }
        let mut way = Vec::new();
        let mut here = best.1;
        while here != start {
            let (at, before, _) = known[&here];
            way.push(at);
            here = before;
        }
        way.reverse();
        (way, arrives)
    }

    /// The height of the next place in the grid. A slope is looked at halfway too,
    /// where a step would be all on one side.
    fn climbs(&self, from: Vec3, to: Vec3) -> Option<f32> {
        if let Some(y) = self.step(from, to) {
            return Some(y);
        }
        let half = from.lerp(to, 0.5);
        let half = half.with_y(self.step(from, half)?);
        self.step(half, to)
    }

    /// Whether nothing is between two places.
    pub fn sees(&self, from: Vec3, to: Vec3) -> bool {
        let far = from.distance(to);
        let way = (to - from) / far.max(1e-6);
        let mut solids = self.solids.iter();
        solids.all(|solid| solid.meets(from, way, far).is_none())
    }
}

const AROUND: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

/// A place to look at next, and how long the way over it is at least. The
/// shortest is the greatest.
struct Next(f32, Cell);

impl Ord for Next {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let far = other.0.total_cmp(&self.0);
        far.then_with(|| self.1.cmp(&other.1))
    }
}

impl PartialOrd for Next {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Next {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Next {}
