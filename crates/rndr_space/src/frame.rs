//! One moment of a scene seen by one camera: what drawing, labels, picking
//! and assistive technology all read, so they can't disagree.

use crate::camera::{Camera, Projection};
use crate::curve::{drift, length, mix, smooth, spline, V3};
use crate::scene::{Id, Scene};
use rndr_core::{Color, Rect};
use rndr_paint::items::{Item, Shape};
use std::cmp::Ordering;
use std::sync::Arc;

/// The light of a point on no strand, unless it is given one.
const LONE: Color = Color::rgb(0.6, 0.66, 1.0); // design-lint: Light in the scene.

/// How far from a point, in logical points, the pointer still finds it.
pub const REACH: f32 = 20.0;
/// A point dimmer than this is there to see but not to choose.
const CHOOSABLE: f32 = 0.5;

/// What a frame is taken of, besides the scene: where from, when, and what
/// is brought forward. [`crate::Travel::shot`] makes these; so can a test.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    /// Where it is seen from.
    pub camera: Camera,
    /// Where strands and the shell are in their sway, in radians.
    pub phase: f32,
    /// How far the inside has opened up, 0 (seen from outside a shell) to 1.
    pub reveal: f32,
    /// Points brought forward and by how much, 0 to 1; everything unrelated
    /// falls back by as much.
    pub focus: Vec<(Id, f32)>,
    /// A point to light up a little, such as the one under the pointer.
    pub lit: Option<Id>,
}

impl Shot {
    /// Everything revealed, still, with nothing brought forward.
    pub fn new(camera: Camera) -> Self {
        Self {
            camera,
            phase: 0.0,
            reveal: 1.0,
            focus: Vec::new(),
            lit: None,
        }
    }
}

/// A point as it shows in a [`Frame`].
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    /// Which point.
    pub id: Id,
    /// Its middle, in logical points from the slot's top left.
    pub at: [f32; 2],
    /// Its radius in logical points.
    pub radius: f32,
    /// Distance in front of the camera.
    pub depth: f32,
    /// 0 when hidden to 1 when fully lit.
    pub visibility: f32,
    pub(crate) color: Color,
}

/// A light as the renderer draws it: a point or a glint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bead {
    pub at: [f32; 2],
    pub radius: f32,
    /// Emitted light, brightness included.
    pub light: [f32; 3],
}

/// A strand at this moment.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Swayed {
    pub knots: Vec<V3>,
    /// Brightness from focus and hover.
    pub emphasis: f32,
}

/// An immutable projection of a [`Scene`] into a slot. Positions are logical
/// points from the slot's top left.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub(crate) scene: Arc<Scene>,
    pub(crate) shot: Shot,
    pub(crate) projection: Projection,
    pub(crate) strands: Vec<Swayed>,
    points: Vec<Seen>,
    pub(crate) glints: Vec<Bead>,
}

impl Frame {
    /// `scene` as `shot` in a slot of `size` logical points.
    pub fn new(scene: &Arc<Scene>, shot: Shot, size: [f32; 2]) -> Self {
        let projection = shot.camera.projection(size);
        let reveal = shot.reveal.clamp(0.0, 1.0);
        let opened = smooth(0.45, 0.96, reveal);
        let focused: f32 = shot.focus.iter().map(|(_, a)| a).sum::<f32>().min(1.0);
        let own = |id: &Id| -> f32 {
            shot.focus
                .iter()
                .filter(|(f, _)| f == id)
                .map(|(_, a)| a)
                .sum()
        };

        // Each strand is as bright as the most prominent point on it.
        let mut near = vec![0.0f32; scene.strands.len()];
        let mut lit = vec![false; scene.strands.len()];
        for (point, placed) in scene.points.iter().zip(&scene.placed) {
            for &n in &placed.strands {
                near[n] = near[n].max(own(&point.id));
                lit[n] |= shot.lit.as_ref() == Some(&point.id);
            }
        }
        let strands: Vec<Swayed> = scene
            .strands
            .iter()
            .zip(&scene.laid)
            .enumerate()
            .map(|(n, (strand, laid))| Swayed {
                knots: drift(
                    &laid.knots,
                    &laid.held,
                    turn(laid.seed),
                    shot.phase,
                    strand.drift,
                ),
                emphasis: (1.0 - 0.94 * (focused - near[n]).max(0.0))
                    * if lit[n] { 1.42 } else { 1.0 },
            })
            .collect();

        // A little perspective, so nearer points are a little larger, without
        // the closest ones growing over everything.
        let size_at =
            |depth: f32| projection.scale * (projection.distance / depth).sqrt().clamp(0.55, 1.5);
        let points = scene
            .points
            .iter()
            .zip(&scene.placed)
            .filter_map(|(point, placed)| {
                let seen = projection.project(placed.at)?;
                let (shown, grown) = if point.beacon {
                    (1.0, mix(0.62, 1.0, reveal))
                } else {
                    (opened, mix(0.12, 1.0, opened))
                };
                let raised = if shot.lit.as_ref() == Some(&point.id) || own(&point.id) > 0.5 {
                    1.26
                } else {
                    1.0
                };
                let color = point.color.unwrap_or_else(|| {
                    placed
                        .strands
                        .first()
                        .map_or(LONE, |&n| scene.strands[n].color)
                });
                Some(Seen {
                    id: point.id.clone(),
                    at: seen.at,
                    radius: point.radius * grown * raised * size_at(seen.depth),
                    depth: seen.depth,
                    visibility: shown * (1.0 - 0.93 * (focused - own(&point.id)).max(0.0)),
                    color,
                })
            })
            .collect();

        let glints = scene
            .strands
            .iter()
            .zip(&strands)
            .flat_map(|(strand, swayed)| {
                let projection = &projection;
                strand.glints.iter().filter_map(move |&t| {
                    let world = spline(&swayed.knots, t);
                    let seen = projection.project(world)?;
                    // Seen through a shell only where the strand itself is.
                    let through = if strand.core > 0.0 { 1.0 } else { opened };
                    let inside = scene.shell.map_or(1.0, |shell| {
                        1.0 - smooth(0.86, 1.04, length(world) / shell.radius)
                    });
                    let light = 1.35 * through * inside * swayed.emphasis;
                    Some(Bead {
                        at: seen.at,
                        radius: 3.0 * projection.scale, // design-lint: A glint drawn in the scene.
                        light: emitted(strand.color, light),
                    })
                })
            })
            .collect();
        Self {
            scene: scene.clone(),
            shot,
            projection,
            strands,
            points,
            glints,
        }
    }

    /// It would draw and behave the same as `other`.
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        // Time alone changes nothing in a scene with nothing that sways.
        let still = Shot {
            phase: self.shot.phase,
            ..other.shot.clone()
        };
        let shot = if self.scene.sways() {
            &other.shot
        } else {
            &still
        };
        Arc::ptr_eq(&self.scene, &other.scene)
            && self.shot == *shot
            && self.projection == other.projection
    }

    /// The slot size it was made for, in logical points.
    pub fn size(&self) -> [f32; 2] {
        self.projection.size
    }

    /// What it is a frame of.
    pub fn shot(&self) -> &Shot {
        &self.shot
    }

    /// The projection, to place something else in the same space.
    pub fn projection(&self) -> &Projection {
        &self.projection
    }

    /// Every point in front of the camera, in scene order, including those
    /// outside the slot or faded out.
    pub fn points(&self) -> &[Seen] {
        &self.points
    }

    /// The point called `id`, when it is in front of the camera.
    pub fn point(&self, id: &str) -> Option<&Seen> {
        self.points.iter().find(|p| p.id == *id)
    }

    /// Whether `point` is bright enough and far enough inside the slot to
    /// choose.
    pub fn choosable(&self, point: &Seen) -> bool {
        point.visibility >= CHOOSABLE && self.projection.contains(point.at)
    }

    /// The point under `at`: the brightest, then the nearest on screen, then
    /// the nearest in space, then the first by id, so the answer never
    /// depends on the order the scene was listed in.
    pub fn pick(&self, at: [f32; 2]) -> Option<&Id> {
        self.pick_with(at, &[])
    }

    /// [`Self::pick`], where a label's box counts as its point.
    pub(crate) fn pick_with(&self, at: [f32; 2], labels: &[(Id, Rect)]) -> Option<&Id> {
        self.points
            .iter()
            .filter(|p| self.choosable(p))
            .filter_map(|p| {
                let away = (p.at[0] - at[0]).hypot(p.at[1] - at[1]);
                if away <= REACH.max(p.radius + 6.0) {
                    return Some((p, away));
                }
                labels
                    .iter()
                    .any(|(id, rect)| *id == p.id && rect.contains(at[0], at[1]))
                    // Behind any point the pointer is actually on.
                    .then_some((p, away + REACH * 100.0))
            })
            .min_by(|(a, x), (b, y)| {
                b.visibility
                    .total_cmp(&a.visibility)
                    .then(x.total_cmp(y))
                    .then(a.depth.total_cmp(&b.depth))
                    .then_with(|| -> Ordering { a.id.cmp(&b.id) })
            })
            .map(|(p, _)| &p.id)
    }

    /// The named points that can be chosen, for [`rndr_paint::items`]: the
    /// keyboard and assistive technology.
    pub fn items(&self) -> Vec<Item<Id>> {
        self.points
            .iter()
            .filter(|p| self.choosable(p))
            .filter_map(|p| {
                let name = self.scene.point(&p.id)?.name()?;
                let shape = Shape::circle(p.at.map(f64::from), f64::from(p.radius));
                Some(
                    Item::new(p.id.clone(), shape)
                        .named(name)
                        .reach(f64::from(REACH - p.radius).max(6.0)),
                )
            })
            .collect()
    }

    /// Every strand on screen as line segments, for labels to keep off. At
    /// rest rather than swaying, so a strand never brushes a label aside.
    pub(crate) fn lines(&self) -> Vec<([f32; 2], [f32; 2])> {
        let mut lines = Vec::new();
        let strands = self.scene.strands.iter().zip(&self.scene.laid);
        for ((strand, laid), swayed) in strands.zip(&self.strands) {
            // Text is easily read over a faint one.
            if strand.brightness * swayed.emphasis < 0.5 {
                continue;
            }
            let steps = (laid.knots.len() - 1) * 6;
            let mut last = None;
            for step in 0..=steps {
                let world = spline(&laid.knots, step as f32 / 6.0);
                let next = self.projection.project(world).map(|p| p.at);
                if let (Some(from), Some(to)) = (last, next) {
                    lines.push((from, to));
                }
                last = next;
            }
        }
        lines
    }

    /// Every light to draw, glints first.
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    pub(crate) fn beads(&self) -> impl Iterator<Item = Bead> + '_ {
        self.glints
            .iter()
            .copied()
            .chain(self.points.iter().map(|p| Bead {
                at: p.at,
                radius: p.radius,
                light: emitted(p.color, 1.4 * p.visibility),
            }))
    }
}

/// How far a strand's sway is offset from the others'.
pub(crate) fn turn(seed: u32) -> f32 {
    (seed % 628) as f32 / 100.0
}

/// A bead's light: its color whitened a little, as something hot is.
fn emitted(color: Color, light: f32) -> [f32; 3] {
    [color.r, color.g, color.b].map(|c| (c + 0.19) * light)
}
