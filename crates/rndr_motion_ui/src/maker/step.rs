//! What is drawn on something that is there already, or drawn again.

use std::sync::Arc;

use rndr_motion::glam::Vec3;
use rndr_motion::{
    Bench, Built, Corner, Design, Flat, Form, Make, ObjectId, OrbitCamera, Sketch, Spot, Touch,
    What,
};

use super::{stencil, Maker, Stencil};
use crate::editor::{Editor, Mode};
use crate::modeling::{insert, round_off, unmirrored, Made};

/// How large what is drawn is at first, as a share of what it is on, and how deep.
const FIRST: f32 = 0.4;
const DEEP: f32 = 0.25;
/// Further than this is all the way through.
const THROUGH: f32 = 1.02;

/// A step of something, which is what is drawn then.
pub(super) struct Drawn {
    pub id: ObjectId,
    pub step: u32,
    design: Design,
    bench: Bench,
    is_first: bool,
    /// Whether it takes away. `None` when there is nothing to take away from.
    pub cuts: Option<bool>,
    /// Where it ends on the outside when it does, and where it starts when it doesn't.
    outer: f32,
    inner: f32,
    /// How deep it is to go all the way through.
    pub far: f32,
    /// What is there, as seen from in front of the drawing.
    pub guide: Vec<Vec<[f32; 2]>>,
    /// The middle of what is started from, and how large that is.
    middle: [f32; 2],
    unit: f32,
}

impl Drawn {
    /// The steps with `sketch` as the one that is drawn.
    pub fn design(&self, sketch: &Sketch) -> Design {
        let mut design = self.design.clone();
        let own = Flat {
            outline: sketch.outline.clone(),
            holes: sketch.holes.clone(),
        };
        match design.step_mut(self.step).map(|step| &mut step.what) {
            Some(What::Pull {
                drawing,
                range,
                cuts,
                ..
            }) => {
                *drawing = own;
                *cuts = self.cuts == Some(true);
                *range = if *cuts {
                    [-sketch.thick, self.outer]
                } else if self.is_first {
                    [self.inner, self.inner + sketch.thick]
                } else {
                    [self.inner, sketch.thick]
                };
            }
            Some(What::Spin { drawing, cuts, .. }) => {
                *drawing = own;
                *cuts = self.cuts == Some(true);
            }
            _ => {}
        }
        design
    }

    /// What it comes to, and what is wrong with it.
    pub fn make(&mut self, sketch: &Sketch) -> (Option<Arc<Form>>, Option<String>) {
        match self.bench.build(&self.design(sketch), false) {
            Ok(built) => {
                let own = built.problems.iter().find(|(step, _)| *step == self.step);
                let why = own.map(|(_, why)| why.to_string());
                (Some(built.form), why)
            }
            Err(error) => (None, Some(error.to_string())),
        }
    }

    pub fn outline(&self, stencil: Stencil) -> Vec<Corner> {
        let mut corners = stencil.outline();
        let mut ends = [[f32::MAX; 2], [f32::MIN; 2]];
        for corner in &corners {
            for way in 0..2 {
                ends[0][way] = ends[0][way].min(corner.at[way]);
                ends[1][way] = ends[1][way].max(corner.at[way]);
            }
        }
        let long = (ends[1][0] - ends[0][0]).max(ends[1][1] - ends[0][1]);
        for corner in &mut corners {
            corner.at = [0, 1].map(|way| {
                let off = corner.at[way] - (ends[0][way] + ends[1][way]) * 0.5;
                round_off(self.middle[way] + off * self.unit / long)
            });
        }
        corners
    }
}

/// The lines of `built` that show from in front of `spot`.
fn guide(built: &Built, spot: &Spot) -> Vec<Vec<[f32; 2]>> {
    let seen = |at: Vec3| spot.seen(at).0;
    let edges = built.edges().into_iter();
    let shown = edges.filter(|e| e.outs.iter().flatten().any(|out| out.dot(spot.out) > 0.02));
    let mut lines: Vec<Vec<[f32; 2]>> = shown
        .map(|edge| edge.line.iter().map(|at| seen(*at)).collect())
        .collect();
    // Something round ends where it bends away.
    let form = &built.form;
    let place = |at: Vec3| at * form.size() + form.middle();
    let eye = (spot.out * 1e4) / form.size();
    let outline = form.outline(eye).into_iter();
    lines.extend(outline.map(|ends| ends.map(|at| seen(place(at))).to_vec()));
    lines
}

/// How far `corners` of a box reach along `way`.
fn reach(form: &Form, way: Vec3) -> [f32; 2] {
    let (middle, half) = (form.middle().dot(way), form.size() * 0.5);
    let far = (half * way.abs()).element_sum();
    [middle - far, middle + far]
}

/// Looking at what faces `out`, a little from the side.
fn camera(out: Vec3) -> OrbitCamera {
    let is_flat = out.y.abs() > 0.9;
    OrbitCamera {
        yaw: if is_flat { 0.0 } else { out.x.atan2(out.z) } + 0.5,
        pitch: if is_flat { 0.9 * out.y.signum() } else { 0.35 },
        ..OrbitCamera::default()
    }
}

impl Editor {
    fn draw(&mut self, drawn: Drawn, sketch: Sketch, out: Vec3) {
        let color = self
            .document()
            .object(drawn.id)
            .map_or(rndr_core::Color::WHITE, |object| object.color);
        self.pause();
        self.maker = Maker::drawing(drawn, sketch, color, camera(out));
        if self.maker.is_none() {
            self.status = "That can't be drawn on".into();
        }
        self.measure_shape();
    }

    /// Draw on what is at `touch`.
    pub(crate) fn draw_on(&mut self, made: Made, touch: Touch) {
        let side = made.built.side(touch.side);
        let is_flat = side.iter().all(|[a, b, c]| {
            let out = (*b - *a).cross(*c - *a);
            // One that is next to nothing has no way that it faces.
            out.length() < 1e-7 || out.normalize().dot(touch.out) > 0.9995
        });
        let form = Arc::clone(&made.built.form);
        let touch = unmirrored(&made.design, touch);
        // Something round has no way that it faces, so the nearest straight one is as good.
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        let share = |axis: &Vec3| touch.out.dot(*axis).abs();
        let near = axes
            .into_iter()
            .max_by(|a, b| share(a).total_cmp(&share(b)));
        let out = match near {
            Some(axis) if !is_flat => axis * touch.out.dot(axis).signum(),
            _ => touch.out,
        };
        let mut spot = Spot::facing(touch.at, out);
        let [low, high] = reach(&form, out);
        // Something round is drawn on from in front of all of it.
        let before = if is_flat {
            0.0
        } else {
            high - touch.at.dot(out)
        };
        let (right, up) = (spot.right(), spot.up);
        let ends = if is_flat {
            // The mirrored one is as large.
            let glass = |at: Vec3| {
                let there = Touch { at, ..touch };
                unmirrored(&made.design, there).at
            };
            let all = side.iter().flatten().map(|at| glass(*at));
            all.fold([[f32::MAX; 2], [f32::MIN; 2]], |[low, high], at| {
                let at = [at.dot(right), at.dot(up)];
                [
                    [low[0].min(at[0]), low[1].min(at[1])],
                    [high[0].max(at[0]), high[1].max(at[1])],
                ]
            })
        } else {
            let [a, b] = [reach(&form, right), reach(&form, up)];
            [[a[0], b[0]], [a[1], b[1]]]
        };
        let own = [touch.at.dot(right), touch.at.dot(up)];
        let middle = [0, 1].map(|way| (ends[0][way] + ends[1][way]) * 0.5);
        let size = [0, 1].map(|way| ends[1][way] - ends[0][way]);
        spot.at += right * (middle[0] - own[0]) + up * (middle[1] - own[1]) + out * before;
        spot.on = is_flat.then_some(touch.side);
        let tidy = |v: f32| (v * 20.0).round() / 20.0;
        let place = [0, 1].map(|way| {
            let off = own[way] - middle[way];
            // Right in the middle is what is meant most often.
            if off.abs() < size[way] * 0.12 {
                0.0
            } else {
                tidy(off)
            }
        });
        let unit = round_off(size[0].min(size[1]) * FIRST).max(0.02);
        let long = high - low;
        let deep = round_off(before + long * DEEP).max(0.01);
        let margin = if is_flat { 0.0 } else { long * 0.1 };
        let mut design = made.design.clone();
        let step = insert(
            &mut design,
            What::Pull {
                spot,
                drawing: Flat::rectangle(unit, unit),
                range: [-deep, margin],
                cuts: true,
            },
        );
        let drawn = Drawn {
            id: made.id,
            step,
            design,
            bench: Bench::default(),
            is_first: false,
            cuts: Some(true),
            outer: margin,
            inner: -before - margin,
            far: long * THROUGH + before,
            guide: guide(&made.built, &spot),
            middle: place,
            unit,
        };
        let sketch = Sketch {
            outline: stencil::square(place, unit * 0.5, 1.0),
            holes: Vec::new(),
            make: Make::Standing,
            thick: deep,
            soft: 0.0,
        };
        self.draw(drawn, sketch, out);
    }

    /// Draw a step again.
    pub(crate) fn draw_step(&mut self, made: Made, id: u32) {
        let design = made.design;
        let Some(at) = design.steps.iter().position(|step| step.id == id) else {
            return;
        };
        let is_first = at == 0;
        let mut before = design.clone();
        before.steps.truncate(at);
        let mut bench = Bench::default();
        let there = bench.build(&before, false).ok();
        let (spot, drawing, range, make, cuts) = match &design.steps[at].what {
            What::Pull {
                spot,
                drawing,
                range,
                cuts,
            } => (*spot, drawing.clone(), *range, Make::Standing, *cuts),
            What::Spin {
                spot,
                drawing,
                cuts,
            } => (*spot, drawing.clone(), [0.0, 1.0], Make::Spun, *cuts),
            _ => return,
        };
        let long = there.as_ref().map_or(3.0, |built| {
            let [low, high] = reach(&built.form, spot.out);
            high - low
        });
        let thick = match (cuts, is_first) {
            (true, _) => -range[0],
            (false, true) => range[1] - range[0],
            (false, false) => range[1],
        };
        let drawn = Drawn {
            id: made.id,
            step: id,
            bench,
            is_first,
            cuts: (!is_first).then_some(cuts),
            outer: if cuts { range[1] } else { 0.0 },
            inner: if cuts { 0.0 } else { range[0] },
            far: (long * THROUGH).max(thick),
            guide: there.map_or_else(Vec::new, |built| guide(&built, &spot)),
            middle: [0.0; 2],
            unit: 1.0,
            design,
        };
        let sketch = Sketch {
            outline: drawing.outline,
            holes: drawing.holes,
            make,
            thick,
            soft: 0.0,
        };
        self.draw(drawn, sketch, spot.out);
    }

    /// Go back with a step that was drawn. `false` when it can't be done.
    pub(super) fn finish_drawn(&mut self, drawn: &Drawn, sketch: &Sketch) -> bool {
        if !self.remake(drawn.id, &drawn.design(sketch)) {
            return false;
        }
        self.returned = true;
        self.model.step = Some(drawn.step);
        self.model.over = None;
        if self.mode != Mode::Sketch {
            self.mode = Mode::Handles(rndr_motion::Tool::Move);
        }
        true
    }
}
