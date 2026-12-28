//! The cross-sections of a smooth body, which are pulled on right in the view.

use rndr_motion::glam::Vec3;
use rndr_motion::{Corner, Design, Make, Rib, Sketch, Spot, Step, View, What};

use super::{along, far, round_off, Made, ModelHold, Part};
use crate::editor::Editor;

/// How far from a corner the pointer still has it, and from a line.
const DOT: f32 = 11.0;
const LINE: f32 = 7.0;
/// Two cross-sections are at least this far apart.
const APART: f32 = 0.02;
/// Looking nearly along a cross-section, places in it say little.
const EDGE_ON: f32 = 0.2;

/// What of a cross-section is held.
pub(crate) struct RibHold {
    step: u32,
    rib: usize,
    corner: Option<usize>,
}

/// The cross-sections, in the scene.
pub(crate) struct RibMarks {
    /// Each with whether it is the picked one.
    pub lines: Vec<(Vec<Vec3>, bool)>,
    pub dots: Vec<(Vec3, bool)>,
}

fn bent(rib: &Rib) -> Vec<[f32; 2]> {
    let sketch = Sketch {
        outline: rib.outline.clone(),
        holes: Vec::new(),
        make: Make::Standing,
        thick: 1.0,
        soft: 0.0,
    };
    sketch.lines().swap_remove(0)
}

/// Half way from one to the other.
fn between(a: &Rib, b: &Rib) -> Rib {
    let half = |a: f32, b: f32| round_off((a + b) * 0.5);
    let corners = a.outline.iter().zip(&b.outline).map(|(a, b)| Corner {
        at: [0, 1].map(|way| half(a.at[way], b.at[way])),
        round: half(a.round, b.round),
    });
    Rib {
        at: half(a.at, b.at),
        outline: corners.collect(),
    }
}

/// The corner on the other side of the middle that is just like `at`.
pub(super) fn twin(outline: &[Corner], at: usize) -> Option<usize> {
    let own = outline[at].at;
    let is_twin = |c: &Corner| (c.at[0] + own[0]).abs() < 2e-3 && (c.at[1] - own[1]).abs() < 2e-3;
    let other = outline.iter().position(is_twin)?;
    (other != at).then_some(other)
}

/// Move a corner along one way, and its twin with it.
pub(super) fn put(outline: &mut [Corner], corner: usize, way: usize, to: f32) {
    let twin = twin(outline, corner);
    outline[corner].at[way] = to;
    if let Some(twin) = twin {
        outline[twin].at[way] = if way == 0 { -to } else { to };
    }
}

pub(super) fn blend(step: &Step) -> Option<(&Spot, &Vec<Rib>)> {
    match &step.what {
        What::Blend { spot, ribs, .. } => Some((spot, ribs)),
        _ => None,
    }
}

/// The place under the pointer in the cross-section `at` far along.
fn on_rib(made: &Made, view: View, spot: &Spot, at: f32, point: [f32; 2], near: Vec3) -> [f32; 2] {
    let back = made.place.inverse();
    let eye = view.camera.eye();
    let ray = view.place(point, 1.0) - eye;
    let (start, ray) = (back.transform_point3(eye), back.transform_vector3(ray));
    let facing = ray.dot(spot.out);
    let place = if facing.abs() > EDGE_ON * ray.length() {
        start + ray * ((at + spot.at.dot(spot.out) - start.dot(spot.out)) / facing)
    } else {
        back.transform_point3(view.place_beside(point, near))
    };
    spot.seen(place).0
}

impl RibHold {
    pub(super) fn pulled(
        &self,
        made: &Made,
        view: View,
        [press, at]: [[f32; 2]; 2],
        snap: Option<f32>,
    ) -> Option<Design> {
        let near = |v: f32| snap.map_or(round_off(v), |step| (v / step).round() * step);
        let mut design = made.design.clone();
        let step = design.step_mut(self.step)?;
        let What::Blend { spot, ribs, .. } = &mut step.what else {
            return None;
        };
        let spot = *spot;
        let own = ribs.get(self.rib)?.clone();
        match self.corner {
            Some(corner) => {
                let was = own.outline.get(corner)?.at;
                let place = made.place.transform_point3(spot.place(was, own.at));
                let [from, to] =
                    [press, at].map(|point| on_rib(made, view, &spot, own.at, point, place));
                let to = [0, 1].map(|way| near(was[way] + to[way] - from[way]));
                let outline = &mut ribs[self.rib].outline;
                let twin = twin(outline, corner);
                outline[corner].at = to;
                if let Some(twin) = twin {
                    outline[twin].at = [-to[0], to[1]];
                }
            }
            None => {
                let middle = spot.place([0.0; 2], own.at);
                let from = made.place.transform_point3(middle);
                let way = made.place.transform_vector3(spot.out);
                let by = along(view, at, from, way)? - along(view, press, from, way)?;
                let low = match self.rib.checked_sub(1) {
                    Some(before) => ribs[before].at + APART,
                    None => f32::NEG_INFINITY,
                };
                let after = ribs.get(self.rib + 1);
                let high = after.map_or(f32::INFINITY, |r| r.at - APART);
                ribs[self.rib].at = near(own.at + by).clamp(low, high.max(low));
            }
        }
        design.check().ok()?;
        Some(design)
    }
}

impl Editor {
    /// The cross-section under the pointer, and the corner.
    fn rib_at(&self, view: View, at: [f32; 2]) -> Option<(usize, Option<usize>)> {
        let (made, step) = self.shown_step()?;
        let (spot, ribs) = blend(&step)?;
        let shown = |place: [f32; 2], out: f32| {
            view.project(made.place.transform_point3(spot.place(place, out)))
        };
        let dots = ribs.iter().enumerate().flat_map(|(index, rib)| {
            let corners = rib.outline.iter().enumerate();
            corners.map(move |(corner, c)| (index, corner, c.at, rib.at))
        });
        // Those of the picked one are in front of the others.
        let own = self.model.rib.map(|(rib, _)| rib);
        let dot = dots
            .filter_map(|(rib, corner, place, out)| {
                let off = far(shown(place, out)?, at);
                (off < DOT).then_some((rib, corner, off))
            })
            .min_by(|a, b| {
                let order = (Some(a.0) != own).cmp(&(Some(b.0) != own));
                order.then(a.2.total_cmp(&b.2))
            });
        if let Some((rib, corner, _)) = dot {
            return Some((rib, Some(corner)));
        }
        let mut best: Option<(usize, f32)> = None;
        for (index, rib) in ribs.iter().enumerate() {
            let line: Vec<_> = bent(rib).into_iter().map(|p| shown(p, rib.at)).collect();
            for (n, from) in line.iter().enumerate() {
                let (Some(a), Some(b)) = (*from, line[(n + 1) % line.len()]) else {
                    continue;
                };
                let (on, _) = super::nearest(at, [a, b]);
                let off = far(on, at);
                if off < LINE && best.is_none_or(|(_, best)| off < best) {
                    best = Some((index, off));
                }
            }
        }
        best.map(|(rib, _)| (rib, None))
    }

    /// Take hold of a cross-section under the pointer. Whether there was one.
    pub(super) fn take_rib(&mut self, view: View, at: [f32; 2]) -> bool {
        if self.mode.models() {
            return false;
        }
        let (Some((rib, corner)), Some((made, step))) = (self.rib_at(view, at), self.shown_step())
        else {
            return false;
        };
        self.model.rib = Some((rib, corner));
        let hold = RibHold {
            step: step.id,
            rib,
            corner,
        };
        self.hold(made, ModelHold::Rib(hold), at);
        true
    }

    pub(super) fn rib_marks(&self, made: &Made, step: &Step) -> Option<RibMarks> {
        if self.mode.models() {
            return None;
        }
        let (spot, ribs) = blend(step)?;
        let own = self.model.rib;
        let place = |at: [f32; 2], out: f32| made.place.transform_point3(spot.place(at, out));
        let mut marks = RibMarks {
            lines: Vec::new(),
            dots: Vec::new(),
        };
        for (index, rib) in ribs.iter().enumerate() {
            let is_own = own.is_some_and(|(rib, _)| rib == index);
            let line = bent(rib).into_iter().map(|p| place(p, rib.at));
            let mut line: Vec<Vec3> = line.collect();
            line.extend(line.first().copied());
            marks.lines.push((line, is_own));
            for (at, corner) in rib.outline.iter().enumerate() {
                let picked = own == Some((index, Some(at)));
                marks.dots.push((place(corner.at, rib.at), picked));
            }
        }
        Some(marks)
    }

    fn change_ribs(&mut self, change: impl FnOnce(&mut Vec<Rib>)) {
        self.change_step(|what| {
            if let What::Blend { ribs, .. } = what {
                change(ribs);
            }
        });
    }

    pub(super) fn next_rib(&mut self, part: Part, on: bool) {
        let Some((_, step)) = self.shown_step() else {
            return;
        };
        let Some((_, ribs)) = blend(&step) else {
            return;
        };
        let next = |at: Option<usize>, count: usize| match (at, on) {
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
            (None, true) => 0,
            (None, false) => count - 1,
        };
        let (rib, corner) = self.model.rib.unzip();
        let corner = corner.flatten();
        self.model.rib = Some(match part {
            Part::Section => (next(rib, ribs.len()), corner),
            Part::Corner => {
                let count = ribs[0].outline.len();
                (rib.unwrap_or(0), Some(next(corner, count)))
            }
        });
    }

    pub(super) fn add_rib(&mut self) {
        let picked = self.model.rib.map(|(rib, _)| rib);
        let mut added = None;
        self.change_ribs(|ribs| {
            let last = ribs.len() - 1;
            // Without one, where there is the most room.
            let room = |i: &usize| ribs[i + 1].at - ribs[*i].at;
            let widest = (0..last).max_by(|a, b| room(a).total_cmp(&room(b)));
            let after = picked.or(widest).unwrap_or(0);
            let new = if after >= last {
                // One further on, and the same as the last.
                let far = (ribs[last].at - ribs[last - 1].at).max(APART);
                Rib {
                    at: round_off(ribs[last].at + far * 0.5),
                    ..ribs[last].clone()
                }
            } else {
                between(&ribs[after], &ribs[after + 1])
            };
            ribs.insert(after + 1, new);
            added = Some((after + 1, None));
        });
        self.model.rib = added;
    }

    pub(super) fn remove_rib(&mut self) {
        let Some((rib, _)) = self.model.rib.take() else {
            return;
        };
        self.change_ribs(|ribs| {
            if ribs.len() > 2 {
                ribs.remove(rib);
            }
        });
    }

    pub(super) fn add_rib_corner(&mut self) {
        let Some((rib, Some(corner))) = self.model.rib else {
            return;
        };
        self.change_ribs(|ribs| {
            for rib in ribs {
                let count = rib.outline.len();
                let [a, b] = [rib.outline[corner], rib.outline[(corner + 1) % count]];
                let new = Corner {
                    at: [0, 1].map(|way| round_off((a.at[way] + b.at[way]) * 0.5)),
                    round: a.round.max(b.round),
                };
                rib.outline.insert(corner + 1, new);
            }
        });
        self.model.rib = Some((rib, Some(corner + 1)));
    }

    pub(super) fn remove_rib_corner(&mut self) {
        let Some((rib, Some(corner))) = self.model.rib else {
            return;
        };
        self.change_ribs(|ribs| {
            for rib in ribs.iter_mut().filter(|rib| rib.outline.len() > 3) {
                rib.outline.remove(corner);
            }
        });
        self.model.rib = Some((rib, None));
    }
}
