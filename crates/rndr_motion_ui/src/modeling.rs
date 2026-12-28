//! Modeling: pulling on the sides of something, taking the sharpness off its edges,
//! drawing on it, and going back to each step that made it.

use std::cell::RefCell;
use std::sync::{Arc, OnceLock};

use rndr_kit::{Icon, PointerEvent};
use rndr_motion::glam::{Mat4, Vec3};
use rndr_motion::{
    ArrayKind, Bench, Built, Corner, Design, EdgeId, EdgeLine, Edit, Flat, Form, Object, ObjectId,
    Printer, Problem, Rib, Scene3d, Shape, Side, Spot, Step, Tool, Touch, View, What,
};

use crate::editor::{number, Drag, Editor, Mode, Pick, CLICK};
use crate::level::MODEL_STEPS;
use crate::shelf::Section;

mod panel;
mod ribs;

use ribs::{RibHold, RibMarks};

/// How far from an edge the pointer still has it, in points.
const NEAR: f32 = 9.0;
/// Things that are remembered as they were made.
const KNOWN: usize = 6;
/// How large a bevel is at first, as a share of the shortest side.
const FIRST_BEVEL: f32 = 0.08;
/// Triangles that are shown at most for a side or a step.
const SHOWN: usize = 4000;
/// Names for how large something is along X, Y and Z.
const LONG: [&str; 3] = ["Wide", "High", "Deep"];

/// What can be done with the steps of the selected object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StepAct {
    /// Show what a step is, or stop that.
    Pick(u32),
    /// Take the step out that shows.
    Remove,
    /// Change what was drawn for it.
    Redraw,
    /// Have it take away, or add.
    Cuts(bool),
    /// Have it be round, or flat.
    Round(bool),
    /// Bevel every edge that there is.
    AllEdges,
    /// Have the other half be like this one.
    Mirror,
    /// Hollow the solid into a thin-walled shell.
    Shell,
    /// Repeat the solid in a linear or radial array.
    Array,
    /// Switch an array step between linear (`false`) and radial (`true`).
    ArrayRadial(bool),
    /// Sweep a round profile along a curved path.
    Sweep,
    /// What a mirror goes between, or the way back when that is so already.
    Toward(Vec3),
    /// Have it bend through its cross-sections, or go straight from each to the next.
    Smooth(bool),
    /// Pick the next cross-section or corner, or with `false` the one before.
    Next(Part, bool),
    /// Add one after the one that is picked. A corner is added to every cross-section.
    Add(Part),
    /// Take the picked one out. A corner is taken out of every cross-section.
    TakeOut(Part),
}

/// What a smooth body is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// A cross-section.
    Section,
    /// A corner of each of them.
    Corner,
}

/// A number of the step that shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepNumber {
    /// How large what is drawn is: 0 for across, 1 for up.
    Drawn(usize),
    /// How far it goes in or out.
    Depth,
    /// How large a bevel is.
    Size,
    /// Where the middle of a mirror is.
    Middle,
    /// Wall thickness of a shell step.
    Thickness,
    /// Number of copies in an array step.
    Copies,
    /// Step distance of a linear array.
    ArrayStep,
    /// Total sweep angle (in degrees) of a radial array.
    ArrayAngle,
    /// Total twist angle (in degrees) of a sweep step.
    Twist,
    /// End-of-path scale multiplier (in percent) of a sweep step.
    ScaleEnd,
    /// Where the picked cross-section is.
    Rib,
    /// Where the picked corner is: 0 for across, 1 for up.
    Corner(usize),
    /// How round that is, in percent.
    Round,
}

/// Something that can be modeled, as it is now.
#[derive(Clone)]
pub(crate) struct Made {
    pub id: ObjectId,
    pub design: Design,
    pub built: Built,
    edges: Arc<Vec<EdgeLine>>,
    /// From the space of the design into the scene.
    pub place: Mat4,
}

struct Known {
    shape: Shape,
    size: Vec3,
    design: Design,
    built: Built,
    edges: Arc<Vec<EdgeLine>>,
}

/// What is under the pointer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Over {
    Edge(ObjectId, EdgeLine),
    Side(ObjectId, Side),
}

/// What the editor knows about modeling.
#[derive(Default)]
pub(crate) struct Modeling {
    bench: RefCell<Bench>,
    known: RefCell<Vec<Known>>,
    /// What was made last, which is about to be looked at.
    fresh: RefCell<Option<Built>>,
    /// The step of the selected object that shows.
    pub step: Option<u32>,
    /// A cross-section of that, and a corner of it.
    pub rib: Option<(usize, Option<usize>)>,
    pub over: Option<Over>,
    /// The last size of a bevel.
    size: Option<f32>,
}

/// Something that is pulled on to model it.
pub(crate) struct ModelDrag {
    id: ObjectId,
    made: Made,
    hold: ModelHold,
    press: [f32; 2],
    moved: bool,
}

enum ModelHold {
    /// Its `side`, from a place and along a way in the scene.
    Side {
        touch: Touch,
        from: Vec3,
        way: Vec3,
    },
    /// The size of the bevel `step`, which was this large. A point is `unit` wide there.
    Bevel {
        design: Design,
        step: u32,
        size: f32,
        unit: f32,
        is_new: bool,
    },
    Rib(RibHold),
}

/// What is drawn over the view while something is modeled.
#[derive(Default)]
pub(crate) struct Marks {
    /// The side or the step that is meant.
    pub sides: Vec<[Vec3; 3]>,
    /// Edges, and whether each is the one under the pointer.
    pub lines: Vec<(Vec<Vec3>, bool)>,
    pub ribs: Option<RibMarks>,
}

/// What a mirror goes between.
struct Glass {
    toward: Vec3,
    middle: f32,
}

impl Glass {
    /// The mirror that is the last thing done, which goes on after what is added.
    fn of(design: &Design) -> Option<Self> {
        match design.steps.last()?.what {
            What::Mirror { toward, middle } => Some(Self { toward, middle }),
            _ => None,
        }
    }

    fn is_behind(&self, at: Vec3) -> bool {
        at.dot(self.toward) > self.middle + 1e-5
    }

    fn turned(&self, way: Vec3) -> Vec3 {
        way - self.toward * (2.0 * way.dot(self.toward))
    }

    fn place(&self, at: Vec3) -> Vec3 {
        at - self.toward * (2.0 * (at.dot(self.toward) - self.middle))
    }

    fn edge(&self, id: EdgeId) -> EdgeId {
        if !self.is_behind(id.at) {
            return id;
        }
        let between = id.between.map(|side| Side {
            mirrored: false,
            ..side
        });
        EdgeId {
            between,
            at: self.place(id.at),
        }
    }

    fn touch(&self, touch: Touch) -> Touch {
        if !self.is_behind(touch.at) {
            return touch;
        }
        Touch {
            side: Side {
                mirrored: false,
                ..touch.side
            },
            at: self.place(touch.at),
            out: self.turned(touch.out),
            ..touch
        }
    }
}

/// `touch` on the half that is there before a mirror at the end.
pub(crate) fn unmirrored(design: &Design, touch: Touch) -> Touch {
    Glass::of(design).map_or(touch, |glass| glass.touch(touch))
}

/// Add a step, before a mirror at the end so that both halves get it.
pub(crate) fn insert(design: &mut Design, what: What) -> u32 {
    let has_mirror = Glass::of(design).is_some();
    let id = design.add(what);
    let count = design.steps.len();
    if has_mirror {
        design.steps.swap(count - 1, count - 2);
    }
    id
}

fn mean(all: impl Iterator<Item = Vec3>) -> Vec3 {
    let (sum, count) = all.fold((Vec3::ZERO, 0.0), |(sum, n), at| (sum + at, n + 1.0));
    sum / f32::max(count, 1.0)
}

fn far(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The place between `a` and `b` that is nearest to `at`, and how far along it is.
fn nearest(at: [f32; 2], [a, b]: [[f32; 2]; 2]) -> ([f32; 2], f32) {
    let way = [b[0] - a[0], b[1] - a[1]];
    let long = (way[0] * way[0] + way[1] * way[1]).max(1e-9);
    let share = ((at[0] - a[0]) * way[0] + (at[1] - a[1]) * way[1]) / long;
    let share = share.clamp(0.0, 1.0);
    ([a[0] + way[0] * share, a[1] + way[1] * share], share)
}

/// How far along a line, in lengths of `way`, the pointer is nearest to it.
pub(crate) fn along(view: View, at: [f32; 2], from: Vec3, way: Vec3) -> Option<f32> {
    let eye = view.place(at, 0.0);
    let ray = (view.place(at, 1.0) - eye).normalize_or_zero();
    let (long, unit) = (way.length(), way.normalize_or_zero());
    let share = ray.dot(unit);
    // Looking right along it, the pointer says nothing.
    if share.abs() > 0.985 || long == 0.0 {
        return None;
    }
    let off = from - eye;
    Some((share * off.dot(ray) - off.dot(unit)) / (1.0 - share * share) / long)
}

/// How wide a point is at a place of the scene.
fn point_at(view: View, at: Vec3) -> f32 {
    let Some(on) = view.project(at) else {
        return 0.0;
    };
    view.place_beside([on[0] + 1.0, on[1]], at)
        .distance(view.place_beside(on, at))
}

impl Made {
    pub fn step(&self, id: u32) -> Option<&Step> {
        self.design.step(id)
    }

    fn ray(&self, view: View, at: [f32; 2]) -> (Vec3, Vec3) {
        let back = self.place.inverse();
        let eye = view.place(at, 0.0);
        let ray = view.place(at, 1.0) - eye;
        (back.transform_point3(eye), back.transform_vector3(ray))
    }

    pub fn touch(&self, view: View, at: [f32; 2]) -> Option<Touch> {
        let (start, step) = self.ray(view, at);
        self.built.touch(start, step)
    }

    /// The edge under the pointer, unless it is on the other side of the thing.
    fn edge(&self, view: View, at: [f32; 2]) -> Option<&EdgeLine> {
        let mut best: Option<(&EdgeLine, f32)> = None;
        for edge in self.edges.iter() {
            let line = edge.line.windows(2);
            for ends in line {
                let ends = [ends[0], ends[1]].map(|at| self.place.transform_point3(at));
                let [Some(a), Some(b)] = ends.map(|at| view.project(at)) else {
                    continue;
                };
                let (on, share) = nearest(at, [a, b]);
                let off = far(on, at);
                if off > NEAR || best.is_some_and(|(_, best)| off >= best) {
                    continue;
                }
                // Seen from here nothing of it may be in front.
                let eye = view.camera.eye();
                let place = ends[0].lerp(ends[1], share);
                let back = self.place.inverse();
                let (start, step) = (
                    back.transform_point3(eye),
                    back.transform_vector3(place - eye),
                );
                let hidden = self.built.touch(start, step).is_some_and(|t| t.far < 0.995);
                if !hidden {
                    best = Some((edge, off));
                }
            }
        }
        best.map(|(edge, _)| edge)
    }

    fn line(&self, line: &[Vec3]) -> Vec<Vec3> {
        let all = line.iter().map(|at| self.place.transform_point3(*at));
        all.collect()
    }
}

/// What a step is called, with a picture of it.
fn named(step: &Step, is_first: bool) -> (&'static str, Icon) {
    match &step.what {
        What::Pull { .. } if is_first => ("Shape", Icon::Square),
        What::Spin { .. } if is_first => ("Spun shape", Icon::Circle),
        What::Blend { .. } if is_first => ("Smooth body", Icon::Layers),
        What::Sweep { .. } if is_first => ("Swept shape", Icon::Layers),
        what if what.cuts() => ("Cut", Icon::Scissors),
        What::Pull { .. } | What::Spin { .. } | What::Blend { .. } | What::Sweep { .. } => {
            ("Added", Icon::Plus)
        }
        What::Shell { .. } => ("Shell", Icon::Square),
        What::Array { .. } => ("Array", Icon::Layers),
        What::Bevel {
            edges, round: true, ..
        } if edges.len() == 1 => ("Round edge", Icon::PenTool),
        What::Bevel { round: true, .. } => ("Round edges", Icon::PenTool),
        What::Bevel { .. } => ("Flat edges", Icon::PenTool),
        What::Mirror { .. } => ("Mirror", Icon::PanelLeft),
    }
}

/// The corners on the left and right, and at the top and bottom.
fn ends(corners: &[Corner]) -> [[f32; 2]; 2] {
    let mut ends = [[f32::INFINITY; 2], [f32::NEG_INFINITY; 2]];
    for way in 0..2 {
        for corner in corners {
            ends[0][way] = ends[0][way].min(corner.at[way]);
            ends[1][way] = ends[1][way].max(corner.at[way]);
        }
    }
    ends
}

/// Which of X, Y and Z a way goes along, when it does.
fn axis(way: Vec3) -> Option<usize> {
    (0..3).find(|axis| way[*axis].abs() > 0.99)
}

/// A body to start from: low at both ends and higher in the middle.
fn body() -> Design {
    let rib = |at: f32, wide: f32, high: f32, low: f32| {
        let (x, round) = (wide * 0.5, 0.45);
        let corners = [[-x, low], [x, low], [x * 0.8, high], [-x * 0.8, high]];
        Rib {
            at,
            outline: corners.map(|at| Corner { at, round }).into(),
        }
    };
    Design::new(What::Blend {
        spot: Spot::STANDING,
        ribs: vec![
            rib(-1.0, 0.7, 0.45, 0.1),
            rib(-0.3, 1.0, 0.8, 0.0),
            rib(0.4, 1.0, 0.7, 0.0),
            rib(1.0, 0.6, 0.35, 0.1),
        ],
        smooth: true,
        cuts: false,
    })
}

/// The object for something smooth, standing on the floor.
pub(crate) fn body_object(color: rndr_core::Color) -> Option<Object> {
    static FORM: OnceLock<Option<Arc<Form>>> = OnceLock::new();
    let form = FORM.get_or_init(|| Some(Bench::default().build(&body(), true).ok()?.form));
    let shape = Shape::Made(Arc::clone(form.as_ref()?));
    Some(Object::new(shape, "Body", color))
}

impl Editor {
    /// Whether this is a place to model something, and not a game or a video.
    pub(crate) fn models(&self) -> bool {
        self.document().models()
    }

    /// Whether nothing plays or moves here.
    pub(crate) fn is_still(&self) -> bool {
        self.prints() || self.models()
    }

    /// How many of what a field shows are one in the scene.
    fn unit(&self) -> f32 {
        if self.prints() {
            Printer::UNIT
        } else {
            1.0
        }
    }

    /// `id` as it is modeled. `None` for what has no inside.
    pub(crate) fn made(&self, id: ObjectId) -> Option<Made> {
        let object = self.document().object(id)?;
        let cube = self.document().placed(id, self.frame)?.cube;
        let size = object.scale.at(0.0);
        let mut known = self.model.known.borrow_mut();
        let at = known
            .iter()
            .position(|k| k.size == size && k.shape == object.shape);
        let own = match at {
            Some(at) => known.remove(at),
            None => {
                let mut bench = self.model.bench.borrow_mut();
                let design = bench.design_of(&object.shape, size)?;
                let fresh = self.model.fresh.take();
                let fresh = fresh.filter(|built| built.form.design() == Some(&design));
                let built = match fresh {
                    Some(built) => built,
                    None => bench.build(&design, false).ok()?,
                };
                Known {
                    shape: object.shape.clone(),
                    size,
                    edges: Arc::new(built.edges()),
                    design,
                    built,
                }
            }
        };
        let form = &own.built.form;
        let made = Made {
            id,
            design: own.design.clone(),
            built: own.built.clone(),
            edges: Arc::clone(&own.edges),
            place: cube.model()
                * Mat4::from_scale(form.size().recip())
                * Mat4::from_translation(-form.middle()),
        };
        known.truncate(KNOWN - 1);
        known.insert(0, own);
        Some(made)
    }

    /// The selected object, when it is the only one.
    pub(crate) fn made_one(&self) -> Option<Made> {
        if self.is_several() {
            return None;
        }
        self.made(self.object()?.id())
    }

    /// The step that shows.
    fn shown_step(&self) -> Option<(Made, Step)> {
        let id = self.model.step?;
        let made = self.made_one()?;
        let step = made.step(id)?.clone();
        Some((made, step))
    }

    /// Whether the cross-sections of the selected step can be pulled now.
    pub(crate) fn shows_ribs(&self) -> bool {
        self.shown_step()
            .is_some_and(|(_, step)| matches!(step.what, What::Blend { .. }))
    }

    /// What `design` comes to, as a change of the object `id`. What can't be done of it is
    /// said, and the rest is there.
    fn remade(&mut self, id: ObjectId, design: &Design, finished: bool) -> Option<Edit> {
        let built = self.model.bench.borrow_mut().build(design, finished);
        match built {
            Ok(built) => {
                let own = self.model.step;
                let trouble = built.problems.iter().find(|(step, _)| Some(*step) == own);
                let trouble = trouble.or(built.problems.first());
                self.status = trouble.map_or_else(String::new, |(_, why)| why.to_string());
                let to = Arc::clone(&built.form);
                self.model.fresh.replace(Some(built));
                Some(Edit::Remake { id, to })
            }
            Err(error) => {
                self.status = error.to_string();
                None
            }
        }
    }

    /// Change the steps of an object. Whether that could be done.
    pub(crate) fn remake(&mut self, id: ObjectId, design: &Design) -> bool {
        self.pause();
        let Some(edit) = self.remade(id, design, true) else {
            return false;
        };
        let said = self.status.clone();
        self.edit(edit);
        if self.status.is_empty() {
            self.status = said;
            return true;
        }
        false
    }

    /// Change the step that shows.
    fn change_step(&mut self, change: impl FnOnce(&mut What)) {
        let Some((made, step)) = self.shown_step() else {
            return;
        };
        let mut design = made.design;
        let mut what = step.what;
        change(&mut what);
        if let Some(own) = design.step_mut(step.id) {
            own.what = what;
        }
        self.remake(made.id, &design);
    }

    pub(crate) fn step_act(&mut self, act: StepAct) {
        match act {
            StepAct::Pick(id) => {
                let shows = self.model.step == Some(id);
                self.model.step = (!shows).then_some(id);
                self.model.rib = None;
            }
            StepAct::Remove => self.remove_step(),
            StepAct::Redraw => self.redraw(),
            StepAct::Cuts(to) => self.change_step(|what| match what {
                What::Pull { cuts, range, .. } if *cuts != to => {
                    *cuts = to;
                    // In becomes out.
                    *range = [-range[1], -range[0]];
                }
                What::Spin { cuts, .. } | What::Blend { cuts, .. } | What::Sweep { cuts, .. } => {
                    *cuts = to
                }
                _ => {}
            }),
            StepAct::Round(to) => self.change_step(|what| {
                if let What::Bevel { round, .. } = what {
                    *round = to;
                }
            }),
            StepAct::AllEdges => self.bevel_all(),
            StepAct::Mirror => self.mirror(),
            StepAct::Shell => self.shell(),
            StepAct::Array => self.array(),
            StepAct::ArrayRadial(radial) => self.change_step(|what| {
                if let What::Array { kind } = what {
                    *kind = match (*kind, radial) {
                        (ArrayKind::Linear { count, .. }, true) => ArrayKind::Radial {
                            origin: Vec3::ZERO,
                            axis: Vec3::Y,
                            count,
                            angle: std::f32::consts::TAU,
                        },
                        (ArrayKind::Radial { count, .. }, false) => ArrayKind::Linear {
                            step: Vec3::new(1.5, 0.0, 0.0),
                            count,
                        },
                        (same, _) => same,
                    };
                }
            }),
            StepAct::Sweep => self.sweep(),
            StepAct::Toward(way) => self.change_step(|what| {
                if let What::Mirror { toward, middle } = what {
                    if toward.dot(way).abs() > 0.5 {
                        (*toward, *middle) = (-*toward, -*middle);
                    } else {
                        // It goes through the same place when that is the middle.
                        (*toward, *middle) = (-way, 0.0);
                    }
                }
            }),
            StepAct::Smooth(to) => self.change_step(|what| match what {
                What::Blend { smooth, .. } | What::Sweep { smooth, .. } => *smooth = to,
                _ => {}
            }),
            StepAct::Next(part, on) => self.next_rib(part, on),
            StepAct::Add(Part::Section) => self.add_rib(),
            StepAct::Add(Part::Corner) => self.add_rib_corner(),
            StepAct::TakeOut(Part::Section) => self.remove_rib(),
            StepAct::TakeOut(Part::Corner) => self.remove_rib_corner(),
        }
    }

    /// Take the step out that shows.
    pub(crate) fn remove_step(&mut self) {
        let Some((made, step)) = self.shown_step() else {
            return;
        };
        let mut design = made.design;
        design.steps.retain(|own| own.id != step.id);
        if self.remake(made.id, &design) || !design.steps.is_empty() {
            self.model.step = None;
            self.model.rib = None;
        }
    }

    fn redraw(&mut self) {
        if let Some((made, step)) = self.shown_step() {
            self.draw_step(made, step.id);
        }
    }

    fn bevel_all(&mut self) {
        let Some((made, step)) = self.shown_step() else {
            return;
        };
        // As it is before that step.
        let mut before = made.design.clone();
        let at = before.steps.iter().position(|own| own.id == step.id);
        before.steps.truncate(at.unwrap_or(0));
        let built = self.model.bench.borrow_mut().build(&before, false);
        let Ok(built) = built else {
            return;
        };
        let all = built.edges().into_iter().filter(|edge| edge.sticks_out);
        let all: Vec<EdgeId> = all.map(|edge| edge.id).collect();
        self.change_step(|what| {
            if let What::Bevel { edges, .. } = what {
                *edges = all;
            }
        });
    }

    fn mirror(&mut self) {
        let Some(made) = self.made_one() else {
            return;
        };
        let mut design = made.design;
        let middle = made.built.form.middle();
        // Where 0 is in what was drawn, when that is as good as the middle.
        let middle = if middle.x.abs() < 0.05 * made.built.form.size().x {
            0.0
        } else {
            middle.x
        };
        let id = design.add(What::Mirror {
            toward: Vec3::NEG_X,
            middle: -middle,
        });
        if self.remake(made.id, &design) {
            self.model.step = Some(id);
        }
    }

    fn shell(&mut self) {
        let Some(made) = self.made_one() else {
            return;
        };
        let mut design = made.design;
        let thickness = (made.built.form.size().min_element() * 0.12).clamp(0.02, 0.5);
        let top = made
            .built
            .touch(
                made.built.form.middle() + Vec3::Y * (made.built.form.size().y + 1.0),
                Vec3::NEG_Y,
            )
            .map(|t| t.side)
            .into_iter()
            .collect();
        let id = design.add(What::Shell {
            thickness: round_off(thickness),
            open: top,
        });
        if self.remake(made.id, &design) {
            self.model.step = Some(id);
        }
    }

    fn array(&mut self) {
        let Some(made) = self.made_one() else {
            return;
        };
        let mut design = made.design;
        let stride = (made.built.form.size().x * 1.4).max(0.5);
        let id = design.add(What::Array {
            kind: ArrayKind::Linear {
                step: Vec3::new(round_off(stride), 0.0, 0.0),
                count: 3,
            },
        });
        if self.remake(made.id, &design) {
            self.model.step = Some(id);
        }
    }

    fn sweep(&mut self) {
        let Some(made) = self.made_one() else {
            return;
        };
        let mut design = made.design;
        let size = made.built.form.size();
        let mid = made.built.form.middle();
        let rx = size.x * 0.5;
        let ry = size.y * 0.3;
        let diam = (size.min_element() * 0.2).clamp(0.05, 0.4);
        let id = design.add(What::Sweep {
            drawing: Flat::round(diam, diam),
            path: vec![
                Vec3::new(mid.x + rx * 0.8, mid.y - ry, mid.z),
                Vec3::new(mid.x + rx * 1.4, mid.y, mid.z),
                Vec3::new(mid.x + rx * 0.8, mid.y + ry, mid.z),
            ],
            smooth: true,
            twist: 0.0,
            scale_end: 1.0,
            cuts: false,
        });
        if self.remake(made.id, &design) {
            self.model.step = Some(id);
        }
    }

    /// How large a bevel is that nobody pulled.
    fn first_bevel(&self, made: &Made) -> f32 {
        let own = made.built.form.size().min_element() * FIRST_BEVEL;
        let last = self.model.size.filter(|size| *size < own * 6.0);
        last.unwrap_or_else(|| ((own * 100.0).round() / 100.0).max(0.01))
    }

    /// The object under `at` in the view, when it can be modeled. What is selected comes
    /// first when the pointer is on it.
    fn under(&self, view: View, at: [f32; 2]) -> Option<Made> {
        let scene = self.scene();
        let hit = scene.pick(view.share(at), view.aspect())?;
        let id = self.document().objects().get(hit.cube)?.id();
        self.made(id)
    }

    /// What the tool of `mode` would take here.
    fn over(&self, view: View, at: [f32; 2]) -> Option<Over> {
        if self.mode == Mode::Bevel {
            let own = self.made_one();
            let under = self.under(view, at);
            // An edge at its outline can be just beside it.
            for made in [under, own].into_iter().flatten() {
                if let Some(edge) = made.edge(view, at) {
                    return Some(Over::Edge(made.id, edge.clone()));
                }
            }
            return None;
        }
        let made = self.under(view, at)?;
        let touch = made.touch(view, at)?;
        Some(Over::Side(made.id, touch.side))
    }

    pub(crate) fn hover_model(&mut self, view: View, at: [f32; 2]) {
        self.model.over = if self.mode.models() {
            self.over(view, at)
        } else {
            None
        };
    }

    /// Whether a press here is for the tool, and not to turn the view.
    pub(crate) fn press_model(&mut self, event: PointerEvent, view: View) -> bool {
        let at = event.at;
        if self.take_rib(view, at) {
            return true;
        }
        if !self.mode.models() {
            return false;
        }
        match self.mode {
            Mode::Push => self.press_side(view, at),
            Mode::Bevel => self.press_edge(view, at),
            _ => false,
        }
    }

    fn hold(&mut self, made: Made, hold: ModelHold, press: [f32; 2]) {
        self.pause();
        self.project.begin();
        self.drag = Some(Drag::Model(Box::new(ModelDrag {
            id: made.id,
            made,
            hold,
            press,
            moved: false,
        })));
    }

    fn select_for(&mut self, id: ObjectId) {
        if self.selected != Some(Pick::Object(id)) || self.is_several() {
            self.select(Some(Pick::Object(id)));
        }
    }

    fn press_side(&mut self, view: View, at: [f32; 2]) -> bool {
        let Some(made) = self.under(view, at) else {
            return false;
        };
        let Some(touch) = made.touch(view, at) else {
            return false;
        };
        self.select_for(made.id);
        self.model.step = Some(touch.side.step);
        self.model.rib = None;
        let from = made.place.transform_point3(touch.at);
        let way = made.place.transform_vector3(touch.out);
        self.hold(made, ModelHold::Side { touch, from, way }, at);
        true
    }

    fn press_edge(&mut self, view: View, at: [f32; 2]) -> bool {
        if let Some(Over::Edge(id, edge)) = self.over(view, at) {
            let Some(made) = self.made(id) else {
                return false;
            };
            self.select_for(id);
            let edge_id = match Glass::of(&made.design) {
                Some(glass) => glass.edge(edge.id),
                None => edge.id,
            };
            let mut design = made.design.clone();
            let own = self.model.step.and_then(|step| design.step_mut(step));
            if let (true, Some(own)) = (self.level.held.shift, own) {
                // One more for the bevel that shows, with the same size.
                if let What::Bevel { edges, .. } = &mut own.what {
                    edges.push(edge_id);
                    self.remake(id, &design);
                    self.drag = Some(Drag::GivenUp);
                    return true;
                }
            }
            let middle = made.place.transform_point3(mean(edge.line.iter().copied()));
            let size = self.first_bevel(&made);
            let step = insert(
                &mut design,
                What::Bevel {
                    edges: vec![edge_id],
                    size,
                    round: true,
                },
            );
            let hold = ModelHold::Bevel {
                design,
                step,
                size,
                unit: point_at(view, middle),
                is_new: true,
            };
            self.model.step = Some(step);
            self.hold(made, hold, at);
            return true;
        }
        // On one that is there already, to change how large it is.
        let Some(made) = self.under(view, at) else {
            return false;
        };
        let Some(touch) = made.touch(view, at) else {
            return false;
        };
        let step = made.step(touch.side.step);
        let Some((step, size)) = step.and_then(|step| match step.what {
            What::Bevel { size, .. } => Some((step.id, size)),
            _ => None,
        }) else {
            return false;
        };
        self.select_for(made.id);
        self.model.step = Some(step);
        let unit = point_at(view, made.place.transform_point3(touch.at));
        let design = made.design.clone();
        let hold = ModelHold::Bevel {
            design,
            step,
            size,
            unit,
            is_new: false,
        };
        self.hold(made, hold, at);
        true
    }

    /// The step that something is pulled in, when it is.
    fn model_step(&self) -> Option<f32> {
        self.step(Tool::Move)
    }

    /// The steps of what is pulled on with the pointer at `at`.
    fn pulled(&self, drag: &ModelDrag, view: View, at: [f32; 2]) -> Option<(Design, String)> {
        let times = self.unit();
        match &drag.hold {
            ModelHold::Side { touch, from, way } => {
                let start = along(view, drag.press, *from, *way);
                let now = along(view, at, *from, *way);
                let long = way.length().max(1e-6);
                let by = match (start, now) {
                    (Some(start), Some(now)) => now - start,
                    // From right in front, up is toward us.
                    _ => (drag.press[1] - at[1]) * point_at(view, *from) / long,
                };
                let by = match self.model_step() {
                    Some(step) => (by * long / step).round() * step / long,
                    None => by,
                };
                let said = format!("Pulled {}", number(round_off(by * times)));
                if by == 0.0 {
                    return Some((drag.made.design.clone(), said));
                }
                Some((drag.made.design.moved(touch.side, by)?, said))
            }
            ModelHold::Bevel {
                design,
                step,
                size,
                unit,
                is_new,
            } => {
                let by = if *is_new {
                    far(at, drag.press) * unit
                } else {
                    size + (at[0] - drag.press[0] - at[1] + drag.press[1]) * unit * 0.7
                };
                let by = ((by * 100.0).round() / 100.0).max(0.01);
                let mut design = design.clone();
                if let What::Bevel { size, .. } = &mut design.step_mut(*step)?.what {
                    *size = by;
                }
                let said = format!("Size {}", number(round_off(by * times)));
                Some((design, said))
            }
            ModelHold::Rib(hold) => {
                let design = hold.pulled(&drag.made, view, [drag.press, at], self.model_step())?;
                Some((design, String::new()))
            }
        }
    }

    /// Go on with what is pulled.
    pub(crate) fn pull_model(&mut self, at: [f32; 2], view: View) {
        let Some(Drag::Model(mut drag)) = self.drag.take() else {
            return;
        };
        drag.moved |= far(at, drag.press) >= CLICK;
        if drag.moved {
            match self.pulled(&drag, view, at) {
                Some((design, said)) => {
                    if let Some(edit) = self.remade(drag.id, &design, false) {
                        let trouble = std::mem::take(&mut self.status);
                        self.preview(edit);
                        if self.status.is_empty() {
                            self.status = if trouble.is_empty() { said } else { trouble };
                        }
                    }
                }
                None => {
                    self.status = match drag.hold {
                        ModelHold::Side { .. } if drag.made.is_flat(&drag.hold) => {
                            "It can't go further that way".into()
                        }
                        ModelHold::Side { .. } => "Only a flat side can be pulled".into(),
                        _ => self.status.clone(),
                    };
                }
            }
        }
        self.drag = Some(Drag::Model(drag));
    }

    /// The end of a pull, or of a click.
    pub(crate) fn finish_model(&mut self, drag: ModelDrag) {
        let said = self.status.clone();
        let design = match &drag.hold {
            // One that was only clicked has the size that they have at first.
            ModelHold::Bevel {
                design,
                is_new: true,
                ..
            } if !drag.moved => Some(design.clone()),
            _ if drag.moved => self.made(drag.id).map(|made| made.design),
            _ => None,
        };
        if let Some(design) = design {
            if let ModelHold::Bevel { step, .. } = drag.hold {
                if let Some(What::Bevel { size, .. }) = design.step(step).map(|s| &s.what) {
                    self.model.size = Some(*size);
                }
            }
            if let Some(edit) = self.remade(drag.id, &design, true) {
                let trouble = std::mem::take(&mut self.status);
                self.preview(edit);
                if self.status.is_empty() {
                    self.status = if trouble.is_empty() { said } else { trouble };
                }
            }
        }
        self.project.commit();
        // Undo took a step away that was only begun.
        self.forget_gone_step();
    }

    /// Don't show a step that isn't there any more.
    pub(crate) fn forget_gone_step(&mut self) {
        if self.model.step.is_some() && self.shown_step().is_none() {
            self.model.step = None;
            self.model.rib = None;
        }
    }

    /// Escape goes back one thing at a time. Whether there was one.
    pub(crate) fn leave_model(&mut self) -> bool {
        if self.model.rib.take().is_some() || self.model.step.take().is_some() {
            return true;
        }
        if self.mode.models() {
            self.mode = Mode::Handles(Tool::Move);
            self.model.over = None;
            return true;
        }
        false
    }

    /// A click in the view, to draw on what is there.
    pub(crate) fn click_model(&mut self, view: View, at: [f32; 2]) -> bool {
        if self.shows_ribs() && !self.mode.models() {
            // A click on what is being changed isn't meant to stop that.
            let hit = self.scene().pick(view.share(at), view.aspect());
            let id = hit.and_then(|hit| Some(self.document().objects().get(hit.cube)?.id()));
            let own = self.object().map(Object::id);
            if id.is_some() && id == own {
                self.model.rib = None;
                return true;
            }
        }
        if !self.mode.models() {
            return false;
        }
        let Some(made) = self.under(view, at) else {
            let scene: Scene3d = self.scene();
            if scene.pick(view.share(at), view.aspect()).is_some() {
                self.status = "Only something solid can be modeled".into();
                return true;
            }
            return false;
        };
        if self.mode == Mode::Sketch {
            if let Some(touch) = made.touch(view, at) {
                self.select_for(made.id);
                self.draw_on(made, touch);
            }
        } else {
            self.select_for(made.id);
        }
        true
    }

    /// What to draw over the view.
    pub(crate) fn marks(&self) -> Marks {
        let mut marks = Marks::default();
        let sides = |made: &Made, side: Side| -> Vec<[Vec3; 3]> {
            let all = made.built.side(side).into_iter().take(SHOWN);
            all.map(|c| c.map(|at| made.place.transform_point3(at)))
                .collect()
        };
        match (&self.drag, &self.model.over) {
            (Some(Drag::Model(drag)), _) => {
                if let ModelHold::Side { touch, .. } = &drag.hold {
                    if let Some(made) = self.made(drag.id) {
                        marks.sides = sides(&made, touch.side);
                    }
                }
            }
            (None, Some(over)) if self.mode.models() => match over {
                Over::Edge(id, edge) => {
                    if let Some(made) = self.made(*id) {
                        marks.lines.push((made.line(&edge.line), true));
                    }
                }
                Over::Side(id, side) => {
                    if let Some(made) = self.made(*id) {
                        marks.sides = sides(&made, *side);
                    }
                }
            },
            _ => {}
        }
        if let Some((made, step)) = self.shown_step() {
            let is_first = made.design.steps.first().is_some_and(|s| s.id == step.id);
            let touches = |edge: &&EdgeLine| edge.id.between.iter().any(|s| s.step == step.id);
            if !is_first {
                let lines = made.edges.iter().filter(touches);
                let lines = lines.map(|edge| (made.line(&edge.line), false));
                marks.lines.extend(lines);
            }
            marks.ribs = self.rib_marks(&made, &step);
        }
        marks
    }

    /// The steps of the selected object, each with its name and what is wrong with it.
    fn steps(&self) -> Vec<(u32, &'static str, Icon, Option<Problem>)> {
        let Some(made) = self.made_one() else {
            return Vec::new();
        };
        let problems = &made.built.problems;
        let all = made.design.steps.iter().enumerate();
        all.map(|(at, step)| {
            let (name, icon) = named(step, at == 0);
            let problem = problems.iter().find(|(id, _)| *id == step.id);
            (step.id, name, icon, problem.map(|(_, why)| *why))
        })
        .collect()
    }

    /// Whether what is selected can be modeled.
    pub(crate) fn has_steps(&self) -> bool {
        self.work == crate::editor::Work::Build && self.made_one().is_some()
    }

    /// The number that a field about the step shows.
    pub(crate) fn step_number(&self, which: StepNumber) -> Option<f32> {
        let (made, step) = self.shown_step()?;
        let times = self.unit();
        let is_first = made.design.steps.first().is_some_and(|s| s.id == step.id);
        let rib = |ribs: &[Rib]| {
            let (rib, corner) = self.model.rib?;
            let rib = ribs.get(rib)?.clone();
            let corner = corner.and_then(|at| rib.outline.get(at).copied());
            Some((rib, corner))
        };
        let value = match (&step.what, which) {
            (What::Pull { drawing, .. } | What::Spin { drawing, .. }, StepNumber::Drawn(way)) => {
                let [low, high] = ends(&drawing.outline);
                high[way] - low[way]
            }
            (What::Pull { range, .. }, StepNumber::Depth) if is_first => range[1] - range[0],
            (What::Pull { range, cuts, .. }, StepNumber::Depth) => {
                if *cuts {
                    -range[0]
                } else {
                    range[1]
                }
            }
            (What::Bevel { size, .. }, StepNumber::Size) => *size,
            (What::Mirror { toward, middle }, StepNumber::Middle) => {
                // Along the axis, whichever half it is.
                middle * toward.element_sum().signum()
            }
            (What::Shell { thickness, .. }, StepNumber::Thickness) => *thickness,
            (
                What::Array {
                    kind: ArrayKind::Linear { count, .. } | ArrayKind::Radial { count, .. },
                },
                StepNumber::Copies,
            ) => return Some(*count as f32),
            (
                What::Array {
                    kind: ArrayKind::Linear { step, .. },
                },
                StepNumber::ArrayStep,
            ) => step.length(),
            (
                What::Array {
                    kind: ArrayKind::Radial { angle, .. },
                },
                StepNumber::ArrayAngle,
            ) => return Some(round_off(angle.to_degrees())),
            (What::Sweep { twist, .. }, StepNumber::Twist) => {
                return Some(round_off(twist.to_degrees()))
            }
            (What::Sweep { scale_end, .. }, StepNumber::ScaleEnd) => {
                return Some(round_off(*scale_end * 100.0))
            }
            (What::Blend { ribs, .. }, StepNumber::Rib) => rib(ribs)?.0.at,
            (What::Blend { ribs, .. }, StepNumber::Corner(way)) => rib(ribs)?.1?.at[way],
            (What::Blend { ribs, .. }, StepNumber::Round) => {
                return Some(rib(ribs)?.1?.round * 100.0)
            }
            _ => return None,
        };
        Some(round_off(value * times))
    }

    /// Set the number that `text` is. `None` when it is none.
    pub(crate) fn write_step(&mut self, which: StepNumber, text: &str) -> Option<()> {
        let typed: f32 = text.trim().trim_end_matches('%').trim().parse().ok()?;
        let typed = Some(typed).filter(|v| v.is_finite())?;
        let value = typed / self.unit();
        let (made, step) = self.shown_step()?;
        let is_first = made.design.steps.first().is_some_and(|s| s.id == step.id);
        let picked = self.model.rib;
        self.change_step(|what| match (what, which) {
            (What::Pull { drawing, .. } | What::Spin { drawing, .. }, StepNumber::Drawn(way)) => {
                let [low, high] = ends(&drawing.outline);
                let (long, middle) = (high[way] - low[way], (high[way] + low[way]) * 0.5);
                let times = value / long.max(1e-6);
                let holes = drawing.holes.iter_mut().flatten();
                for corner in drawing.outline.iter_mut().chain(holes) {
                    corner.at[way] = middle + (corner.at[way] - middle) * times;
                }
            }
            (What::Pull { range, .. }, StepNumber::Depth) if is_first => {
                range[1] = range[0] + value;
            }
            (What::Pull { range, cuts, .. }, StepNumber::Depth) => {
                if *cuts {
                    range[0] = -value;
                } else {
                    range[1] = value;
                }
            }
            (What::Bevel { size, .. }, StepNumber::Size) => *size = value,
            (What::Mirror { toward, middle }, StepNumber::Middle) => {
                *middle = value * toward.element_sum().signum();
            }
            (What::Shell { thickness, .. }, StepNumber::Thickness) => {
                *thickness = value.max(0.002);
            }
            (
                What::Array {
                    kind: ArrayKind::Linear { count, .. } | ArrayKind::Radial { count, .. },
                },
                StepNumber::Copies,
            ) => {
                *count = (typed.round() as i32).clamp(2, 64) as u32;
            }
            (
                What::Array {
                    kind: ArrayKind::Linear { step, .. },
                },
                StepNumber::ArrayStep,
            ) => {
                let dir = step.try_normalize().unwrap_or(Vec3::X);
                *step = dir * value.max(0.01);
            }
            (
                What::Array {
                    kind: ArrayKind::Radial { angle, .. },
                },
                StepNumber::ArrayAngle,
            ) => {
                *angle = typed.clamp(-360.0, 360.0).to_radians();
            }
            (What::Sweep { twist, .. }, StepNumber::Twist) => {
                *twist = typed.to_radians();
            }
            (What::Sweep { scale_end, .. }, StepNumber::ScaleEnd) => {
                *scale_end = (typed / 100.0).clamp(0.01, 100.0);
            }
            (What::Blend { ribs, .. }, which) => {
                let Some((rib, corner)) = picked else {
                    return;
                };
                let Some(rib) = ribs.get_mut(rib) else {
                    return;
                };
                let corner = corner.filter(|at| *at < rib.outline.len());
                match (which, corner) {
                    (StepNumber::Rib, _) => rib.at = value,
                    (StepNumber::Corner(way), Some(at)) => {
                        ribs::put(&mut rib.outline, at, way, value)
                    }
                    (StepNumber::Round, Some(at)) => {
                        let round = (typed / 100.0).clamp(0.0, 1.0);
                        for at in [Some(at), ribs::twin(&rib.outline, at)]
                            .into_iter()
                            .flatten()
                        {
                            rib.outline[at].round = round;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        });
        Some(())
    }

    /// The names of the numbers of a step.
    fn step_numbers(&self) -> Vec<(&'static str, StepNumber)> {
        let Some((made, step)) = self.shown_step() else {
            return Vec::new();
        };
        let is_first = made.design.steps.first().is_some_and(|s| s.id == step.id);
        match &step.what {
            What::Pull { spot, .. } => {
                let ways = [spot.right(), spot.up, spot.out].map(axis);
                let name = |way: usize, other| ways[way].map_or(other, |axis| LONG[axis]);
                let depth = if is_first { name(2, "Depth") } else { "Depth" };
                vec![
                    (name(0, "Across"), StepNumber::Drawn(0)),
                    (name(1, "Up"), StepNumber::Drawn(1)),
                    (depth, StepNumber::Depth),
                ]
            }
            What::Spin { .. } => vec![
                ("Radius", StepNumber::Drawn(0)),
                ("High", StepNumber::Drawn(1)),
            ],
            What::Bevel { .. } => vec![("Size", StepNumber::Size)],
            What::Mirror { .. } => vec![("Middle", StepNumber::Middle)],
            What::Shell { .. } => vec![("Wall", StepNumber::Thickness)],
            What::Array {
                kind: ArrayKind::Linear { .. },
            } => vec![
                ("Copies", StepNumber::Copies),
                ("Spacing", StepNumber::ArrayStep),
            ],
            What::Array {
                kind: ArrayKind::Radial { .. },
            } => vec![
                ("Copies", StepNumber::Copies),
                ("Angle", StepNumber::ArrayAngle),
            ],
            What::Sweep { .. } => vec![
                ("Twist", StepNumber::Twist),
                ("End scale", StepNumber::ScaleEnd),
            ],
            // Blend controls live in rib_settings.
            What::Blend { .. } => Vec::new(),
        }
    }
}

impl Made {
    /// Whether what is held is a side that could move.
    fn is_flat(&self, hold: &ModelHold) -> bool {
        match hold {
            ModelHold::Side { touch, .. } => self.design.moved(touch.side, 1e-3).is_some(),
            _ => false,
        }
    }
}

/// Without the last digits of a number that was worked out.
pub(crate) fn round_off(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0
}

/// Something that shows what can be done, for a picture.
pub(crate) fn example() -> Editor {
    let mut editor = Editor::empty();
    let mut design = Design::new(What::Pull {
        spot: Spot::LYING,
        drawing: Flat::rectangle(1.8, 1.2),
        range: [0.0, 0.8],
        cuts: false,
    });
    let top = Side {
        step: 0,
        part: Side::FRONT,
        mirrored: false,
    };
    design.add(What::Pull {
        spot: Spot {
            on: Some(top),
            ..Spot::facing(Vec3::Y * 0.8, Vec3::Y)
        },
        drawing: Flat::round(0.7, 0.7),
        range: [-0.5, 0.0],
        cuts: true,
    });
    let mut bench = Bench::default();
    if let Ok(built) = bench.build(&design, false) {
        let edges = built.edges().into_iter().filter(|edge| edge.sticks_out);
        design.add(What::Bevel {
            edges: edges.map(|edge| edge.id).collect(),
            size: 0.14,
            round: true,
        });
    }
    if let Ok(built) = bench.build(&design, true) {
        let color = editor.next_color();
        let object = Object::new(Shape::Made(built.form), "Model", color);
        editor.edit(Edit::AddGroup(vec![(object, None)]));
    }
    editor
}

impl Editor {
    /// Begin with a block to work on.
    pub(crate) fn start_model(&mut self) {
        self.edit(Edit::SetModels(true));
        let color = self.next_color();
        let block = Object::new(Shape::Cube, "Block", color);
        self.edit(Edit::AddGroup(vec![(block, None)]));
        self.set_up_model();
        self.fresh();
    }

    /// Have what is needed to model at hand, when this is for that.
    pub(crate) fn set_up_model(&mut self) {
        if !self.models() {
            return;
        }
        self.shelf.section = Section::Shapes;
        self.level.snaps = true;
        self.level.step = MODEL_STEPS[0];
        self.show_all_of_it();
    }
}
