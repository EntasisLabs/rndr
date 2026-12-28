//! Solids that are made in steps, each of which can be changed later on.

use std::sync::Arc;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::form::{mesh, Corner, Make, Sketch, SketchError};

#[cfg(feature = "design")]
mod array;
mod baked;
#[cfg(feature = "design")]
mod bench;
#[cfg(feature = "design")]
mod bevel;
pub(crate) mod export_glb;
#[cfg(feature = "design")]
mod shell;
#[cfg(feature = "design")]
mod solid;
#[cfg(feature = "design")]
mod sweep;
#[cfg(all(test, feature = "design"))]
mod tests;
#[cfg(feature = "design")]
mod topology;

pub(crate) use baked::Baked;
#[cfg(feature = "design")]
pub use bench::{Bench, Built, Problem};
#[cfg(feature = "design")]
pub use topology::{EdgeLine, Touch};

/// Steps in one design, edges in a bevel, cross-sections in a blend, points in a sweep, and array copies.
const MOST_STEPS: usize = 200;
const MOST_EDGES: usize = 200;
const MOST_RIBS: usize = 32;
const MOST_PATH: usize = 128;
const MOST_COPIES: u32 = 64;
/// Maximum sweep twist angle in radians (32 full turns).
const MOST_TWIST: f32 = std::f32::consts::TAU * 32.0;
/// How far from the middle anything can be, and how thin or short it can get.
const FARTHEST: f32 = 100.0;
const LEAST: f32 = 0.001;

/// A side of a solid, by what made it. It is still the same one when that is changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Side {
    /// The [`Step::id`] of what made it.
    pub step: u32,
    /// Which of the sides that made: see [`Side::FRONT`] and the others.
    pub part: u16,
    /// Whether it is on the half that [`What::Mirror`] added.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mirrored: bool,
}

impl Side {
    /// The end in the direction of [`Spot::out`].
    pub const FRONT: u16 = 0;
    /// The other end.
    pub const BACK: u16 = 1;

    /// The straight part between corner `index` of the outline and the next. Those of
    /// holes are counted on from the outline.
    pub fn along(index: usize) -> u16 {
        2 + 2 * index as u16
    }

    /// The bend at corner `index`.
    pub fn bend(index: usize) -> u16 {
        3 + 2 * index as u16
    }
}

/// An edge of a solid, and all that it smoothly goes on as.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeId {
    /// The two sides that meet there.
    pub between: [Side; 2],
    /// A place on it. When the same sides meet more than once it is the one nearest to
    /// this.
    pub at: Vec3,
}

/// A flat place that something is drawn on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    /// Where the drawing has its 0.
    pub at: Vec3,
    /// The way out of it, one long.
    pub out: Vec3,
    /// What is up in the drawing, one long and square to [`Self::out`].
    pub up: Vec3,
    /// The side that it is on. When that moves out or in, this does too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Side>,
}

impl Spot {
    /// Standing up and facing the viewer.
    pub const STANDING: Self = Self {
        at: Vec3::ZERO,
        out: Vec3::Z,
        up: Vec3::Y,
        on: None,
    };
    /// Lying on the floor, with the top away from the viewer.
    pub const LYING: Self = Self {
        at: Vec3::ZERO,
        out: Vec3::Y,
        up: Vec3::NEG_Z,
        on: None,
    };
    /// Standing and facing right, with the back of the scene to the right.
    pub const ASIDE: Self = Self {
        at: Vec3::ZERO,
        out: Vec3::X,
        up: Vec3::Y,
        on: None,
    };

    /// One at `at` that faces `out`, with up in the drawing as near to up as it gets.
    pub fn facing(at: Vec3, out: Vec3) -> Self {
        let out = out.normalize_or(Vec3::Y);
        let up = if out.y.abs() > 0.999 {
            Vec3::NEG_Z * out.y.signum()
        } else {
            Vec3::Y
        };
        Self {
            at,
            out,
            up: up.reject_from_normalized(out).normalize(),
            on: None,
        }
    }

    /// The way right in the drawing.
    pub fn right(&self) -> Vec3 {
        self.up.cross(self.out)
    }

    /// Where a place of the drawing is, this far out of it.
    pub fn place(&self, at: [f32; 2], out: f32) -> Vec3 {
        self.at + self.right() * at[0] + self.up * at[1] + self.out * out
    }

    /// Where in the drawing `place` is, seen from right in front, and how far out.
    pub fn seen(&self, place: Vec3) -> ([f32; 2], f32) {
        let off = place - self.at;
        ([off.dot(self.right()), off.dot(self.up)], off.dot(self.out))
    }

    fn is_ok(&self) -> bool {
        self.at.abs().max_element() <= FARTHEST
            && self.out.is_normalized()
            && self.up.is_normalized()
            && self.out.dot(self.up).abs() < 1e-3
    }
}

/// A flat outline with holes in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Flat {
    /// The corners around it.
    pub outline: Vec<Corner>,
    /// The corners around each hole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Vec<Corner>>,
}

impl Flat {
    /// A rectangle about the middle.
    pub fn rectangle(wide: f32, high: f32) -> Self {
        let (x, y) = (wide * 0.5, high * 0.5);
        let corners = [[-x, -y], [x, -y], [x, y], [-x, y]];
        Self::of(corners.map(Corner::sharp).to_vec())
    }

    /// An oval about the middle.
    pub fn round(wide: f32, high: f32) -> Self {
        let mut all = Self::rectangle(wide, high);
        all.outline.iter_mut().for_each(|corner| corner.round = 1.0);
        all
    }

    /// One without holes.
    pub fn of(outline: Vec<Corner>) -> Self {
        Self {
            outline,
            holes: Vec::new(),
        }
    }

    fn check(&self, make: Make) -> Result<(), SketchError> {
        self.sketch(make, 1.0).check()
    }

    pub(crate) fn sketch(&self, make: Make, thick: f32) -> Sketch {
        Sketch {
            outline: self.outline.clone(),
            holes: self.holes.clone(),
            make,
            thick,
            soft: 0.0,
        }
    }

    /// The outline and then the holes, each with the solid on its left. That is how
    /// [`Side::along`] counts them.
    fn turned(&self) -> Self {
        let mut loops = mesh::oriented(&self.sketch(Make::Standing, 1.0))
            .into_iter()
            .map(|around| around.0);
        Self {
            outline: loops.next().unwrap_or_default(),
            holes: loops.collect(),
        }
    }

    /// The corner that [`Side::along`] counts as `index`, by its loop and place there.
    fn corner(&mut self, mut index: usize) -> Option<(&mut Vec<Corner>, usize)> {
        for corners in std::iter::once(&mut self.outline).chain(&mut self.holes) {
            if index < corners.len() {
                return Some((corners, index));
            }
            index -= corners.len();
        }
        None
    }
}

/// One cross-section of a [`What::Blend`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rib {
    /// How far along [`Spot::out`] it is.
    pub at: f32,
    /// Its corners. All of the ribs have as many, and they go from each to the same one
    /// of the next.
    pub outline: Vec<Corner>,
}

/// How [`What::Array`] repeats a solid.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrayKind {
    /// Copies placed in a straight line, `step` apart.
    Linear {
        /// Offset from one copy to the next.
        step: Vec3,
        /// Total copies including the original (at least 2).
        count: u32,
    },
    /// Copies rotated around an axis passing through `origin`.
    Radial {
        /// A point on the axis of rotation.
        origin: Vec3,
        /// Unit direction of the axis.
        axis: Vec3,
        /// Total copies including the original (at least 2).
        count: u32,
        /// Total sweep angle in radians (for example, `TAU` for a full circle).
        angle: f32,
    },
}

fn is_one_f32(v: &f32) -> bool {
    (*v - 1.0).abs() < 1e-6
}

fn default_scale_end() -> f32 {
    1.0
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

/// What a step does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// Pull a drawing thick.
    Pull {
        /// Where it is drawn.
        spot: Spot,
        /// What is.
        drawing: Flat,
        /// How far out of the drawing it starts and ends.
        range: [f32; 2],
        /// Whether it is taken away from what is there.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cuts: bool,
    },
    /// Spin what is right of the middle of a drawing about its middle.
    Spin {
        /// Where it is drawn.
        spot: Spot,
        /// What is.
        drawing: Flat,
        /// Whether it is taken away from what is there.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cuts: bool,
    },
    /// Go from one cross-section to the next.
    Blend {
        /// Where 0 is. The ribs are in front of it or behind it.
        spot: Spot,
        /// The cross-sections, from the back to the front.
        ribs: Vec<Rib>,
        /// Whether it bends through them, or goes straight from one to the next.
        smooth: bool,
        /// Whether it is taken away from what is there.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cuts: bool,
    },
    /// Sweep a flat cross-section along a 3D path using rotation-minimizing frames.
    Sweep {
        /// The cross-section profile.
        drawing: Flat,
        /// Control points along the 3D path (at least 2).
        path: Vec<Vec3>,
        /// Whether to interpolate a smooth spline through `path` or follow straight segments.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        smooth: bool,
        /// Total twist angle in radians from start to end of the path.
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        twist: f32,
        /// Profile scale factor at the end of the path (starts at 1.0).
        #[serde(default = "default_scale_end", skip_serializing_if = "is_one_f32")]
        scale_end: f32,
        /// Whether it is taken away from what is there.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cuts: bool,
    },
    /// Hollow the existing solid into a thin-walled shell.
    Shell {
        /// Wall thickness in scene units (positive, inward).
        thickness: f32,
        /// Sides to leave open (empty leaves a fully enclosed hollow cavity).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        open: Vec<Side>,
    },
    /// Repeat the existing solid along a linear or radial pattern.
    Array {
        /// Pattern geometry and count.
        kind: ArrayKind,
    },
    /// Take the sharpness off edges. Those that go inwards are filled up.
    Bevel {
        /// Which ones.
        edges: Vec<EdgeId>,
        /// The radius when it is round, and else how much goes off either side.
        size: f32,
        /// Round, or flat.
        round: bool,
    },
    /// Have the other half be like this one.
    Mirror {
        /// The way from the half that stays to the other one, one long.
        toward: Vec3,
        /// How far along that the middle is.
        middle: f32,
    },
}

/// One step of a [`Design`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// What later steps know it by. No other step has it.
    pub id: u32,
    /// What it does.
    pub what: What,
}

/// Why nothing can be made of a [`Design`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesignError {
    /// Something that is drawn in it can't be made.
    Drawing(SketchError),
    /// There are too many steps, edges or cross-sections.
    Many,
    /// A blend needs at least two cross-sections with as many corners each.
    Ribs,
    /// Two steps have the same number.
    Number,
    /// Something is too large, too small, or not a number.
    Size,
    /// Nothing is left of it.
    Empty,
    /// What was made of it doesn't fit it.
    Baked,
}

impl std::fmt::Display for DesignError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Drawing(error) => return error.fmt(f),
            Self::Many => "It has too many steps",
            Self::Ribs => "Each cross-section needs as many corners",
            Self::Number => "Two of its steps are the same one",
            Self::Size => "That size is out of range",
            Self::Empty => "Nothing would be left of it",
            Self::Baked => "The shape in the file is damaged",
        })
    }
}

impl std::error::Error for DesignError {}

impl From<SketchError> for DesignError {
    fn from(error: SketchError) -> Self {
        Self::Drawing(error)
    }
}

/// Steps that make a solid, from the first to the last. A [`Bench`] makes a
/// [`Form`](crate::Form) of them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Design {
    /// The steps.
    pub steps: Vec<Step>,
}

impl Design {
    /// One that starts with `what`.
    pub fn new(what: What) -> Self {
        let mut design = Self::default();
        design.add(what);
        design
    }

    /// Add a step at the end, and get its [`Step::id`].
    pub fn add(&mut self, what: What) -> u32 {
        let id = self.steps.iter().map(|step| step.id).max();
        let id = id.map_or(0, |id| id + 1);
        self.steps.push(Step { id, what });
        id
    }

    /// The step with this [`Step::id`].
    pub fn step(&self, id: u32) -> Option<&Step> {
        self.steps.iter().find(|step| step.id == id)
    }

    /// The same, to change it.
    pub fn step_mut(&mut self, id: u32) -> Option<&mut Step> {
        self.steps.iter_mut().find(|step| step.id == id)
    }

    /// Whether every number in it is one that something can be made of.
    pub fn check(&self) -> Result<(), DesignError> {
        if self.steps.len() > MOST_STEPS {
            return Err(DesignError::Many);
        }
        for (at, step) in self.steps.iter().enumerate() {
            // They go into 32 bits together with a part.
            if step.id >= 1 << 16 || self.steps[..at].iter().any(|other| other.id == step.id) {
                return Err(DesignError::Number);
            }
            step.what.check()?;
        }
        Ok(())
    }

    /// The same this many times as large.
    pub fn grown(&self, times: f32) -> Self {
        let mut design = self.clone();
        let grow = |corners: &mut Vec<Corner>| {
            for corner in corners {
                corner.at = corner.at.map(|v| v * times);
            }
        };
        for step in &mut design.steps {
            match &mut step.what {
                What::Pull {
                    spot,
                    drawing,
                    range,
                    ..
                } => {
                    spot.at *= times;
                    grow(&mut drawing.outline);
                    drawing.holes.iter_mut().for_each(grow);
                    *range = range.map(|v| v * times);
                }
                What::Spin { spot, drawing, .. } => {
                    spot.at *= times;
                    grow(&mut drawing.outline);
                    drawing.holes.iter_mut().for_each(grow);
                }
                What::Blend { spot, ribs, .. } => {
                    spot.at *= times;
                    for rib in ribs {
                        rib.at *= times;
                        grow(&mut rib.outline);
                    }
                }
                What::Sweep { drawing, path, .. } => {
                    grow(&mut drawing.outline);
                    drawing.holes.iter_mut().for_each(grow);
                    path.iter_mut().for_each(|p| *p *= times);
                }
                What::Shell { thickness, .. } => *thickness *= times,
                What::Array { kind } => match kind {
                    ArrayKind::Linear { step, .. } => *step *= times,
                    ArrayKind::Radial { origin, .. } => *origin *= times,
                },
                What::Bevel { edges, size, .. } => {
                    edges.iter_mut().for_each(|edge| edge.at *= times);
                    *size *= times;
                }
                What::Mirror { middle, .. } => *middle *= times,
            }
        }
        design
    }

    /// Move a side `by` along the way it faces, by changing the step that made it. `None`
    /// when that isn't flat, or has no such way to change.
    pub fn moved(&self, side: Side, by: f32) -> Option<Self> {
        let mut design = self.clone();
        let step = design.step_mut(side.step)?;
        match &mut step.what {
            What::Pull {
                drawing,
                range,
                cuts,
                ..
            } => {
                // Seen from inside of a hole everything faces the other way.
                let by = if *cuts { -by } else { by };
                match side.part {
                    Side::FRONT => range[1] += by,
                    Side::BACK => range[0] -= by,
                    part if part % 2 == 0 => {
                        let mut turned = drawing.turned();
                        let (corners, index) = turned.corner(usize::from(part) / 2 - 1)?;
                        slide(corners, index, by)?;
                        *drawing = turned;
                    }
                    _ => return None,
                }
                (range[1] - range[0] >= LEAST).then_some(())?;
            }
            What::Blend { ribs, cuts, .. } => {
                let by = if *cuts { -by } else { by };
                let (first, last) = (0, ribs.len() - 1);
                match side.part {
                    Side::FRONT => ribs[last].at += by,
                    Side::BACK => ribs[first].at -= by,
                    _ => return None,
                }
            }
            What::Spin { .. }
            | What::Sweep { .. }
            | What::Shell { .. }
            | What::Array { .. }
            | What::Bevel { .. }
            | What::Mirror { .. } => return None,
        }
        design.check().ok()?;
        Some(design)
    }
}

/// Move the line from corner `index` to the next out by `by`. Its neighbours keep their
/// direction, and get longer or shorter.
fn slide(corners: &mut [Corner], index: usize, by: f32) -> Option<()> {
    use glam::Vec2;
    let count = corners.len();
    let at = |index: usize| Vec2::from(corners[index % count].at);
    let (a, b) = (at(index), at(index + 1));
    let out = (b - a).normalize_or_zero();
    let out = Vec2::new(out.y, -out.x);
    let moved = |corner: Vec2, other: Vec2| {
        let along = (corner - other).normalize_or_zero();
        let share = along.dot(out);
        // One that goes on nearly the same way would be off to nowhere.
        let way = if share.abs() > 0.2 {
            along / share
        } else {
            out
        };
        corner + way * by
    };
    let (a, b) = (moved(a, at(index + count - 1)), moved(b, at(index + 2)));
    corners[index % count].at = a.to_array();
    corners[(index + 1) % count].at = b.to_array();
    Some(())
}

impl What {
    /// Whether it takes away.
    pub fn cuts(&self) -> bool {
        match self {
            Self::Pull { cuts, .. }
            | Self::Spin { cuts, .. }
            | Self::Blend { cuts, .. }
            | Self::Sweep { cuts, .. } => *cuts,
            Self::Shell { .. } | Self::Array { .. } | Self::Bevel { .. } | Self::Mirror { .. } => {
                false
            }
        }
    }

    /// Where it is drawn, when it is.
    pub fn spot(&self) -> Option<&Spot> {
        match self {
            Self::Pull { spot, .. } | Self::Spin { spot, .. } | Self::Blend { spot, .. } => {
                Some(spot)
            }
            Self::Sweep { .. }
            | Self::Shell { .. }
            | Self::Array { .. }
            | Self::Bevel { .. }
            | Self::Mirror { .. } => None,
        }
    }

    fn check(&self) -> Result<(), DesignError> {
        let near = |v: f32| v.abs() <= FARTHEST;
        if self.spot().is_some_and(|spot| !spot.is_ok()) {
            return Err(DesignError::Size);
        }
        match self {
            Self::Pull { drawing, range, .. } => {
                drawing.check(Make::Standing)?;
                let [from, to] = *range;
                if !near(from) || !near(to) || to - from < LEAST {
                    return Err(DesignError::Size);
                }
            }
            Self::Spin { drawing, .. } => {
                drawing.check(Make::Spun)?;
                if drawing.outline.iter().all(|corner| corner.at[0] < LEAST) {
                    return Err(SketchError::Small.into());
                }
            }
            Self::Blend { ribs, .. } => {
                if ribs.len() > MOST_RIBS {
                    return Err(DesignError::Many);
                }
                let as_many = ribs
                    .iter()
                    .all(|r| r.outline.len() == ribs[0].outline.len());
                if ribs.len() < 2 || !as_many {
                    return Err(DesignError::Ribs);
                }
                for rib in ribs {
                    Flat::of(rib.outline.clone()).check(Make::Standing)?;
                }
                let grows = ribs.windows(2).all(|r| r[1].at - r[0].at >= LEAST);
                if !grows || !ribs.iter().all(|rib| near(rib.at)) {
                    return Err(DesignError::Size);
                }
            }
            Self::Sweep {
                drawing,
                path,
                twist,
                scale_end,
                ..
            } => {
                drawing.check(Make::Standing)?;
                if path.len() > MOST_PATH {
                    return Err(DesignError::Many);
                }
                if path.len() < 2
                    || !twist.is_finite()
                    || twist.abs() > MOST_TWIST
                    || !(LEAST..=100.0).contains(scale_end)
                    || !path
                        .iter()
                        .all(|p| p.is_finite() && p.abs().max_element() <= FARTHEST)
                    || path.windows(2).any(|w| w[0].distance(w[1]) < LEAST)
                {
                    return Err(DesignError::Size);
                }
            }
            Self::Shell { thickness, open } => {
                if open.len() > MOST_EDGES {
                    return Err(DesignError::Many);
                }
                if !(LEAST..=FARTHEST).contains(thickness) {
                    return Err(DesignError::Size);
                }
            }
            Self::Array { kind } => match *kind {
                ArrayKind::Linear { step, count } => {
                    if count > MOST_COPIES {
                        return Err(DesignError::Many);
                    }
                    if count < 2
                        || !step.is_finite()
                        || step.length() < LEAST
                        || step.abs().max_element() > FARTHEST
                    {
                        return Err(DesignError::Size);
                    }
                }
                ArrayKind::Radial {
                    origin,
                    axis,
                    count,
                    angle,
                } => {
                    if count > MOST_COPIES {
                        return Err(DesignError::Many);
                    }
                    if count < 2
                        || !axis.is_normalized()
                        || !origin.is_finite()
                        || origin.abs().max_element() > FARTHEST
                        || !angle.is_finite()
                        || angle.abs() < LEAST
                        || angle.abs() > std::f32::consts::TAU + 1e-4
                    {
                        return Err(DesignError::Size);
                    }
                }
            },
            Self::Bevel { edges, size, .. } => {
                if edges.len() > MOST_EDGES {
                    return Err(DesignError::Many);
                }
                let all = edges
                    .iter()
                    .all(|edge| edge.at.abs().max_element() <= FARTHEST);
                if !(LEAST..=FARTHEST).contains(size) || !all {
                    return Err(DesignError::Size);
                }
            }
            Self::Mirror { toward, middle } => {
                if !toward.is_normalized() || !near(*middle) {
                    return Err(DesignError::Size);
                }
            }
        }
        Ok(())
    }
}

/// What a [`Form`](crate::Form) has when it was made of a [`Design`].
pub(crate) type Kept = Arc<(Design, Baked)>;
