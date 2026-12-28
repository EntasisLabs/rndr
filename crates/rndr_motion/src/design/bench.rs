//! Makes solids of designs, and remembers how far it got.

use std::sync::Arc;

use glam::{DVec3, Vec3};
use manifold_rust::linalg::Vec3 as Place;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, MeshGL64, OpType};

use super::baked::Surface;
use super::bevel::bevel;
use super::topology::Topology;
use super::{
    solid, Baked, Design, DesignError, EdgeId, EdgeLine, Flat, Side, Spot, Step, Touch, What,
};
use crate::form::{Corner, Form, Make};
use crate::scene::Shape;

/// How far something goes into what it is put on, or a cut out of it, so that nothing is
/// left between them.
const LAP: f64 = 1e-3;
/// Places closer than this are one.
const CLOSE: f64 = 1e-5;
/// Pieces for what bumps into it, and how much more room they can take, as a share.
const PIECES: usize = 24;
const LOOSE: f64 = 0.03;
/// Steps that are remembered.
const KNOWN: usize = 64;
/// The smallest part of a solid that isn't a speck, as a share of all of it.
const DUST: f64 = 1e-8;

/// Why a step does nothing, or not all that it says. The others are still made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The edges of a bevel aren't there any more.
    NoEdges,
    /// A bevel has no room.
    TooLarge,
    /// It would leave nothing.
    Nothing,
    /// It has no inside.
    Open,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoEdges => "Its edges are gone",
            Self::TooLarge => "There is no room for it that large",
            Self::Nothing => "It would leave nothing",
            Self::Open => "It has no inside",
        })
    }
}

/// A design that was made.
#[derive(Clone, Debug)]
pub struct Built {
    /// What it looks like.
    pub form: Arc<Form>,
    /// The steps that did nothing, by [`Step::id`], and why.
    pub problems: Vec<(u32, Problem)>,
    topology: Arc<Topology>,
}

impl Built {
    /// Its edges, each with all that it goes on as.
    pub fn edges(&self) -> Vec<EdgeLine> {
        self.topology.lines()
    }

    /// Where a ray comes in, in the space that the design is drawn in.
    pub fn touch(&self, start: Vec3, step: Vec3) -> Option<Touch> {
        self.topology.touch(start, step)
    }

    /// The triangles of a side, to show which one it is.
    pub fn side(&self, side: Side) -> Vec<[Vec3; 3]> {
        let all = self.topology.corners.iter().zip(&self.topology.sides);
        all.filter(|(_, own)| **own == side)
            .map(|(c, _)| c.map(|v| self.topology.places[v as usize].as_vec3()))
            .collect()
    }

    /// The edge that a bevel would find for `id`, as it is now.
    pub fn edge(&self, id: &EdgeId) -> Option<EdgeLine> {
        let at = self.topology.find(id)?;
        self.topology.lines().into_iter().nth(at)
    }
}

#[derive(Clone)]
struct Known {
    step: Step,
    solid: Manifold,
    problem: Option<Problem>,
}

/// Where designs are made. It keeps what each step came to, so that changing the last one
/// takes no longer when there are many before it.
#[derive(Clone, Default)]
pub struct Bench {
    known: Vec<Known>,
}

impl std::fmt::Debug for Bench {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bench")
            .field("known", &self.known.len())
            .finish()
    }
}

impl Bench {
    /// Make `design`. What bumps into it finds a rough box unless it is `finished`, which
    /// takes a little longer.
    pub fn build(&mut self, design: &Design, finished: bool) -> Result<Built, DesignError> {
        design.check()?;
        let same = self.known.iter().zip(&design.steps);
        let same = same
            .take_while(|(known, step)| known.step == **step)
            .count();
        self.known.truncate(same);
        for step in &design.steps[same..] {
            let before = self.known.last().map(|known| &known.solid);
            let (solid, problem) = match take(step, before) {
                Ok(solid) => (solid, None),
                Err(problem) => (before.cloned().unwrap_or_default(), Some(problem)),
            };
            self.known.push(Known {
                step: step.clone(),
                solid,
                problem,
            });
        }
        let problems = self.known.iter();
        let problems = problems.filter_map(|known| Some((known.step.id, known.problem?)));
        let problems = problems.collect();
        let solid = self.known.last().map(|known| &known.solid);
        let solid = solid.filter(|solid| !solid.is_empty());
        let solid = solid.ok_or(DesignError::Empty)?;
        let topology = Topology::of(solid);
        let baked = Baked {
            surface: Surface {
                places: topology.places.iter().map(|at| at.as_vec3()).collect(),
                corners: topology.corners.clone(),
            },
            pieces: pieces(solid, if finished { PIECES } else { 1 }),
        };
        let form = Arc::new(Form::baked(design.clone(), baked)?);
        self.known.truncate(KNOWN);
        Ok(Built {
            form,
            problems,
            topology: Arc::new(topology),
        })
    }

    /// The design that something has, or one that is the same as a shape this large. Its
    /// numbers are in units of the scene, unless it was made longer on one side only since
    /// it was drawn. `None` for what has no inside.
    pub fn design_of(&mut self, shape: &Shape, size: Vec3) -> Option<Design> {
        let pull = |spot: Spot, drawing: Flat, thick: f32| What::Pull {
            spot,
            drawing,
            range: [-thick * 0.5, thick * 0.5],
            cuts: false,
        };
        let what = match shape {
            Shape::Cube => pull(Spot::LYING, Flat::rectangle(size.x, size.z), size.y),
            Shape::Cylinder => pull(Spot::LYING, Flat::round(size.x, size.z), size.y),
            Shape::Sphere => {
                // Only one that is as wide as deep can be spun.
                if (size.x - size.z).abs() > size.x * 1e-3 {
                    return None;
                }
                What::Spin {
                    spot: Spot::STANDING,
                    drawing: Flat::round(size.x, size.y),
                    cuts: false,
                }
            }
            Shape::Made(form) => match (form.design(), form.sketch()) {
                (Some(design), _) => {
                    let times = form.times(size).unwrap_or(1.0);
                    return Some(if times == 1.0 {
                        design.clone()
                    } else {
                        design.grown(times)
                    });
                }
                (None, Some(sketch)) => {
                    let drawing = Flat {
                        outline: sketch.outline.clone(),
                        holes: sketch.holes.clone(),
                    };
                    match sketch.make {
                        Make::Standing => pull(Spot::STANDING, drawing, sketch.thick),
                        Make::Lying => pull(Spot::LYING, drawing, sketch.thick),
                        Make::Spun => What::Spin {
                            spot: Spot::STANDING,
                            drawing: right_way(drawing),
                            cuts: false,
                        },
                    }
                }
                (None, None) => return None,
            },
            Shape::Plane | Shape::Bone => return None,
        };
        let mut design = Design::new(what);
        design.check().ok()?;
        if let Shape::Made(form) = shape {
            let sketch = form.sketch()?;
            let soft = form.soft() * sketch.thick * 0.5;
            if soft > 0.001 && sketch.make != Make::Spun {
                let built = self.build(&design, false).ok()?;
                let is_end = |side: &Side| side.part <= Side::BACK;
                let edges = built.edges().into_iter().map(|edge| edge.id);
                let edges = edges.filter(|id| id.between.iter().any(is_end));
                design.add(What::Bevel {
                    edges: edges.collect(),
                    size: soft,
                    round: true,
                });
            }
        }
        if let Shape::Made(form) = shape {
            let times = form.times(size).unwrap_or(1.0);
            if times != 1.0 {
                design = design.grown(times);
            }
        }
        Some(design)
    }
}

/// What is spun is on the right.
fn right_way(mut drawing: Flat) -> Flat {
    if drawing.outline.iter().all(|corner| corner.at[0] < 1e-3) {
        let all = std::iter::once(&mut drawing.outline).chain(&mut drawing.holes);
        let flip = |corner: &mut Corner| corner.at[0] = -corner.at[0];
        all.flatten().for_each(flip);
    }
    drawing
}

/// What `step` makes of what is there.
fn take(step: &Step, before: Option<&Manifold>) -> Result<Manifold, Problem> {
    let nothing = Manifold::default();
    let there = before.unwrap_or(&nothing);
    let spot = step.what.spot().map(|spot| found(spot, there));
    let spot = spot.unwrap_or(Spot::STANDING);
    let add = |tool: Option<Manifold>, cuts: bool| {
        let tool = tool.ok_or(Problem::Open)?;
        Ok(if cuts {
            there.difference(&tool)
        } else {
            there.union(&tool)
        })
    };
    // A little into what it is on, or out of that.
    let lap = |[from, to]: [f32; 2], cuts: bool| {
        let is_on = spot.on.is_some();
        [
            if is_on && !cuts && from.abs() < 1e-5 {
                -LAP
            } else {
                0.0
            },
            if is_on && cuts && to.abs() < 1e-5 {
                LAP
            } else {
                0.0
            },
        ]
    };
    let solid = match &step.what {
        What::Pull {
            drawing,
            range,
            cuts,
            ..
        } => {
            let more = lap(*range, *cuts);
            let range = [0, 1].map(|end| f64::from(range[end]) + more[end]);
            add(solid::pulled(step.id, &spot, drawing, range), *cuts)?
        }
        What::Spin { drawing, cuts, .. } => add(solid::spun(step.id, &spot, drawing), *cuts)?,
        What::Blend {
            ribs, smooth, cuts, ..
        } => {
            let [first, last] = lap([ribs[0].at, ribs[ribs.len() - 1].at], *cuts);
            let tool = solid::blended(step.id, &spot, ribs, *smooth, [-first, last]);
            add(tool, *cuts)?
        }
        What::Sweep {
            drawing,
            path,
            smooth,
            twist,
            scale_end,
            cuts,
        } => {
            let tool = super::sweep::swept(step.id, drawing, path, *smooth, *twist, *scale_end);
            add(tool, *cuts)?
        }
        What::Shell { thickness, open } => {
            let topology = Topology::of(there);
            super::shell::shelled(there, &topology, step.id, f64::from(*thickness), open)?
        }
        What::Array { kind } => super::array::arrayed(there, *kind)?,
        What::Bevel { edges, size, round } => {
            let topology = Topology::of(there);
            let mut chains: Vec<usize> = edges.iter().filter_map(|id| topology.find(id)).collect();
            chains.sort_unstable();
            chains.dedup();
            if chains.is_empty() {
                return Err(Problem::NoEdges);
            }
            let bevel = bevel(&topology, &chains, step.id, (*size).into(), *round)?;
            let mut solid = there.clone();
            if !bevel.fills.is_empty() {
                solid = solid.union(&Manifold::batch_boolean(&bevel.fills, OpType::Add));
            }
            if !bevel.cuts.is_empty() {
                solid = solid.difference(&Manifold::batch_boolean(&bevel.cuts, OpType::Add));
            }
            solid
        }
        What::Mirror { toward, middle } => mirrored(there, toward.as_dvec3(), (*middle).into())?,
    };
    if solid.status() != Error::NoError {
        return Err(Problem::Open);
    }
    let solid = without_dust(solid.simplify(CLOSE));
    if solid.is_empty() {
        return Err(Problem::Nothing);
    }
    Ok(solid)
}

/// Without the specks that cutting right along a side can leave behind.
fn without_dust(solid: Manifold) -> Manifold {
    let parts = solid.decompose();
    if parts.len() < 2 {
        return solid;
    }
    let least = solid.volume() * DUST;
    // What is hollow has a part that is inside out, and that has to stay.
    let is_speck = |part: &Manifold| part.volume().abs() < least;
    if !parts.iter().any(is_speck) {
        return solid;
    }
    let parts: Vec<Manifold> = parts.into_iter().filter(|part| !is_speck(part)).collect();
    Manifold::compose(&parts)
}

/// `spot` with the side that it is on where that is now.
fn found(spot: &Spot, there: &Manifold) -> Spot {
    let Some(on) = spot.on else {
        return *spot;
    };
    let topology = Topology::of(there);
    let out = spot.out.as_dvec3();
    let target = spot.at.as_dvec3();

    // Collect every triangle matching this Side and outward direction.
    let mut matching: Vec<usize> = Vec::new();
    for (at, _) in topology.corners.iter().enumerate() {
        if topology.sides[at] == on && topology.outs[at].dot(out) >= 0.99 {
            matching.push(at);
        }
    }
    if matching.is_empty() {
        return *spot;
    }

    // Group matching triangles into connected patches via shared vertices so
    // copies created by `What::Array` keep separate face planes instead of
    // averaging across all copies.
    let mut by_vert: std::collections::HashMap<u32, Vec<usize>> = std::collections::HashMap::new();
    for (idx, &tri) in matching.iter().enumerate() {
        for v in topology.corners[tri] {
            by_vert.entry(v).or_default().push(idx);
        }
    }
    let mut visited = vec![false; matching.len()];
    let mut best_dist_sq = f64::INFINITY;
    let mut best_plane = None;
    let mut stack = Vec::new();

    for start in 0..matching.len() {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        stack.push(start);
        let (mut far, mut large) = (0.0_f64, 0.0_f64);
        let mut patch_dist_sq = f64::INFINITY;

        while let Some(local) = stack.pop() {
            let tri = matching[local];
            let corners = topology.corners[tri];
            let [a, b, c] = corners.map(|v| topology.places[v as usize]);
            let area = (b - a).cross(c - a).length();
            let centroid = (a + b + c) / 3.0;
            far += centroid.dot(out) * area;
            large += area;
            for pt in [a, b, c, centroid] {
                patch_dist_sq = patch_dist_sq.min(pt.distance_squared(target));
            }
            for v in corners {
                if let Some(neighbors) = by_vert.get(&v) {
                    for &next in neighbors {
                        if !visited[next] {
                            visited[next] = true;
                            stack.push(next);
                        }
                    }
                }
            }
        }
        if large > 0.0 && patch_dist_sq < best_dist_sq {
            best_dist_sq = patch_dist_sq;
            best_plane = Some(far / large);
        }
    }

    let Some(plane) = best_plane else {
        return *spot;
    };
    let by = plane - target.dot(out);
    // Within what rounding does it stays just where it was drawn.
    if by.abs() < 1e-5 {
        return *spot;
    }
    Spot {
        at: (target + out * by).as_vec3(),
        ..*spot
    }
}

fn mirrored(there: &Manifold, toward: DVec3, middle: f64) -> Result<Manifold, Problem> {
    let back = Place::new(-toward.x, -toward.y, -toward.z);
    let half = there.trim_by_plane(back, -middle);
    if half.is_empty() {
        return Err(Problem::Nothing);
    }
    let mut mesh = half.get_mesh_gl64(-1);
    let count = mesh.num_prop as usize;
    for at in mesh.vert_properties.chunks_exact_mut(count) {
        let place = DVec3::new(at[0], at[1], at[2]);
        let off = place.dot(toward) - middle;
        // Right on the middle, both halves have the same places.
        let place = place - toward * (if off.abs() < 1e-7 { off } else { off * 2.0 });
        at[..3].copy_from_slice(&place.to_array());
    }
    let mut corners = mesh.tri_verts.clone();
    let corners_of = corners.as_chunks_mut::<3>().0;
    corners_of.iter_mut().for_each(|c| c.swap(1, 2));
    let sides = mesh.face_id.iter().map(|id| {
        solid::number(Side {
            mirrored: true,
            ..solid::side(*id)
        })
    });
    let other = Manifold::from_mesh_gl64(&MeshGL64 {
        num_prop: mesh.num_prop,
        tri_verts: corners,
        face_id: sides.collect(),
        vert_properties: std::mem::take(&mut mesh.vert_properties),
        ..MeshGL64::default()
    });
    if other.status() != Error::NoError {
        return Err(Problem::Open);
    }
    Ok(half.union(&other))
}

/// Up to `most` pieces without dents that fill about as much as `solid`.
fn pieces(solid: &Manifold, most: usize) -> Vec<Surface> {
    let size = solid.bounding_box();
    let long = [
        size.max.x - size.min.x,
        size.max.y - size.min.y,
        size.max.z - size.min.z,
    ];
    let long = long.into_iter().fold(0.0, f64::max);
    let around = |solid: &Manifold| solid.convex_hull();
    let loose = |solid: &Manifold| around(solid).volume() - solid.volume();
    // Its sides don't matter any more, so what lies flat becomes one.
    let rough = solid.as_original().simplify(long * 0.001);
    let is_like_it = (rough.volume() - solid.volume()).abs() <= solid.volume() * LOOSE;
    let whole = if is_like_it { rough } else { solid.clone() };
    let enough = whole.volume() * LOOSE;
    let mut done: Vec<Manifold> = Vec::new();
    let mut open: Vec<(f64, Manifold)> = whole
        .decompose()
        .into_iter()
        .map(|part| (loose(&part), part))
        .collect();
    while !open.is_empty() {
        let worst = (0..open.len()).max_by(|a, b| open[*a].0.total_cmp(&open[*b].0));
        let (own, part) = open.swap_remove(worst.unwrap_or(0));
        if own <= enough * 0.2 || done.len() + open.len() + 2 > most {
            done.push(part);
            continue;
        }
        let bounds = part.bounding_box();
        let (low, high) = (bounds.min, bounds.max);
        let mut best: Option<(f64, [(f64, Manifold); 2])> = None;
        for (way, from, to) in [
            (Place::new(1.0, 0.0, 0.0), low.x, high.x),
            (Place::new(0.0, 1.0, 0.0), low.y, high.y),
            (Place::new(0.0, 0.0, 1.0), low.z, high.z),
        ] {
            for share in [0.25, 0.5, 0.75] {
                let (a, b) = part.split_by_plane(way, from + (to - from) * share);
                if a.is_empty() || b.is_empty() {
                    continue;
                }
                let halves = [a, b].map(|half| (loose(&half), half));
                let sum = halves[0].0 + halves[1].0;
                if best.as_ref().is_none_or(|(best, _)| sum < *best) {
                    best = Some((sum, halves));
                }
            }
        }
        match best {
            Some((sum, halves)) if sum < own * 0.95 => open.extend(halves),
            _ => done.push(part),
        }
    }
    let hulls = done.iter().map(|part| {
        let hull = around(part).simplify(long * 0.003);
        let mesh = hull.get_mesh_gl64(-1);
        let count = mesh.num_prop as usize;
        let places = mesh.vert_properties.chunks_exact(count);
        let corners = mesh.tri_verts.as_chunks::<3>().0.iter();
        Surface {
            places: places
                .map(|v| DVec3::new(v[0], v[1], v[2]).as_vec3())
                .collect(),
            corners: corners.map(|c| c.map(|v| v as u32)).collect(),
        }
    });
    hulls.filter(|hull| hull.corners.len() >= 4).collect()
}
