//! Where shapes are made: a flat outline on a board, and beside it what becomes of it.

use std::sync::Arc;

use rndr_core::Color;
use rndr_kit::{view, Icon, PointerButton, PointerEvent, PointerKind, Size, View};
use rndr_motion::glam::Vec3;
use rndr_motion::{
    Copied, Corner, Edit, Form, Kept, Make, Object, ObjectId, OrbitCamera, Printer, Project,
    Scene3d, Shape, Sketch,
};

use crate::editor::{Act, Editor, CLICK};
use crate::figure::figure;
use crate::game::ORBIT;
use crate::shelf::Section;
use crate::{style, VIEWPORT_EFFECT};

mod board;
mod stencil;
mod step;

use board::{Board, Sight, Under};
pub use stencil::Stencil;
use step::Drawn;

/// How thick something can be made with the slider.
const THICK: [f32; 2] = [0.05, 3.0];
/// How many times as large an outline to start from is for something to print.
const PRINTED: f32 = 3.0;
/// How large a hole is that was only clicked, as a share of what shows.
const HOLE: f32 = 0.15;
/// The colour of whoever is there to compare a shape with. They aren't what matters.
const SOMEONE: Color = Color::rgb(0.3, 0.33, 0.4); // design-lint: The colour of a thing in the scene.
/// What a shape is called that nobody named.
const NAMELESS: &str = "Shape";
const MAKES: [(&str, Make, &str); 3] = [
    ("Stand it up", Make::Standing, "Pulled thick"),
    ("Lay it flat", Make::Lying, "Pulled thick"),
    ("Spin it round", Make::Spun, "About the middle line"),
];
const TOOLS: [(&str, Icon, &str, BoardTool); 5] = [
    (
        "Change",
        Icon::Hand,
        "Pull corners and sides",
        BoardTool::Change,
    ),
    (
        "Draw",
        Icon::Pencil,
        "Start a new outline",
        BoardTool::Outline,
    ),
    (
        "Round hole",
        Icon::Circle,
        "Click or drag",
        BoardTool::Round,
    ),
    (
        "Square hole",
        Icon::Square,
        "Click or drag",
        BoardTool::Square,
    ),
    (
        "Draw a hole",
        Icon::Scissors,
        "Any hole you like",
        BoardTool::Hole,
    ),
];

/// What the pointer does on the board.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoardTool {
    /// Pulls corners, sides, holes and all of it.
    #[default]
    Change,
    /// Draws another outline, in one go or corner by corner.
    Outline,
    /// Cuts a round hole.
    Round,
    /// Cuts a hole with four corners.
    Square,
    /// Draws a hole.
    Hole,
}

/// What can be done while a shape is made.
#[derive(Clone, Debug)]
pub enum MakeAct {
    /// Change what the pointer does on the board.
    Tool(BoardTool),
    /// The pointer on the board.
    Board(PointerEvent),
    /// The pointer on the picture of the shape.
    Turn(PointerEvent),
    /// Start again from one of the outlines there are for that.
    Start(Stencil),
    /// The pointer on the picture of one.
    Picture(Stencil, PointerEvent),
    /// Change what becomes of the outline.
    Make(Make),
    /// How thick it is.
    Thick(f32),
    /// Have it take away from what it is drawn on, or stand out of that.
    Cuts(bool),
    /// Have it go all the way through.
    Through,
    /// How soft its edges are, from 0 to 1.
    Soft(f32),
    /// How round the corner is that is picked, or else every one, from 0 to 1.
    Round(f32),
    /// Take the corner out that is picked, or the hole.
    Remove,
    /// End the line that is being drawn.
    Finish,
    /// What it is called.
    Name(String),
    /// Go back without it. That asks first when something was drawn.
    Leave,
    /// Don't go back after all.
    Stay,
    /// Go back with it.
    Done,
    /// Go back with it, and keep the one it was made of as it was.
    AsNew,
}

/// What the pointer holds.
#[derive(Clone, Debug)]
enum Hold {
    /// A line that is being drawn. It has `before` corners from earlier clicks.
    Line { before: usize, moved: bool },
    /// A corner of a line around it, `off` from the pointer.
    Corner { at: [usize; 2], off: [f32; 2] },
    /// All of a hole, or of everything for the outline. It was pressed at `from`.
    All {
        line: usize,
        from: [f32; 2],
        was: Sketch,
    },
    /// A new hole, from its middle.
    Hole { from: [f32; 2] },
    /// The board itself.
    Slide([f32; 2]),
}

/// A shape that is being made.
pub(crate) struct Maker {
    pub name: String,
    /// Nobody typed the name.
    named: bool,
    sketch: Sketch,
    /// What was made of the last sketch that something could be made of.
    form: Arc<Form>,
    trouble: Option<String>,
    tool: BoardTool,
    /// The line that is picked, and a corner of it.
    picked: Option<(usize, Option<usize>)>,
    /// The corners of what is being drawn.
    line: Vec<[f32; 2]>,
    /// Where the pointer is, for what would happen there.
    over: Option<[f32; 2]>,
    hold: Option<Hold>,
    /// The sketch before what is being done to it.
    was: Option<Sketch>,
    undo: Vec<Sketch>,
    redo: Vec<Sketch>,
    sight: Sight,
    camera: OrbitCamera,
    /// How far away the camera is, by how large the shape is.
    away: f32,
    last: [f32; 2],
    color: Color,
    /// What is being changed.
    from: Option<Arc<Form>>,
    /// That is in the library, but not in this scene.
    brought: Option<Kept>,
    /// It is something to print: small, measured in millimetres, and with nobody beside it.
    prints: bool,
    /// It is a step of something that is there.
    drawn: Option<Drawn>,
    /// Going back was asked for, which would lose what was drawn.
    leaving: bool,
}

impl Maker {
    fn new(name: &str, sketch: Sketch, color: Color, from: Option<Arc<Form>>) -> Option<Self> {
        let form = match &from {
            Some(from) => Arc::clone(from),
            None => Arc::new(Form::new(sketch.clone()).ok()?),
        };
        Some(Self {
            name: name.into(),
            named: from.is_some(),
            sight: Sight::around(&sketch),
            sketch,
            form,
            trouble: None,
            tool: BoardTool::default(),
            picked: None,
            line: Vec::new(),
            over: None,
            hold: None,
            was: None,
            undo: Vec::new(),
            redo: Vec::new(),
            camera: OrbitCamera {
                yaw: 0.6,
                pitch: 0.4,
                ..OrbitCamera::default()
            },
            away: 1.9,
            last: [0.0; 2],
            color,
            from,
            brought: None,
            prints: false,
            drawn: None,
            leaving: false,
        })
    }

    /// One that draws a step of something.
    fn drawing(drawn: Drawn, sketch: Sketch, color: Color, camera: OrbitCamera) -> Option<Self> {
        let mut drawn = drawn;
        let form = drawn.make(&sketch).0?;
        let mut maker = Self::new("", sketch, color, Some(form))?;
        maker.from = None;
        maker.camera = camera;
        maker.sight = Sight::with(&maker.sketch, &drawn.guide);
        maker.drawn = Some(drawn);
        maker.make();
        Some(maker)
    }

    /// Have all of it on the board.
    fn look_at_all(&mut self) {
        self.sight = match &self.drawn {
            Some(drawn) => Sight::with(&self.sketch, &drawn.guide),
            None => Sight::around(&self.sketch),
        };
    }

    pub fn is_changed(&self) -> bool {
        !self.undo.is_empty() || self.was.is_some() || !self.line.is_empty()
    }

    /// Whether the edges are a good deal less soft than they are to be.
    fn is_soft_enough(&self) -> bool {
        self.trouble.is_some() || self.drawn.is_some() || self.sketch.soft - self.form.soft() < 0.1
    }

    /// How thick it can be, and in which steps.
    fn thickness(&self) -> ([f32; 2], f32) {
        match &self.drawn {
            Some(drawn) => {
                let step = if drawn.far < 1.0 { 0.01 } else { 0.05 };
                ([0.01, drawn.far.max(0.02)], step)
            }
            None => (THICK, 0.05),
        }
    }

    fn can_be_done(&self) -> bool {
        self.trouble.is_none() && self.line.is_empty()
    }

    /// What is wrong, or what to do next when that isn't plain to see.
    fn note(&self) -> String {
        let draws = matches!(self.tool, BoardTool::Outline | BoardTool::Hole);
        let by_hand = matches!(
            self.hold,
            Some(Hold::Line {
                before: 0,
                moved: true
            })
        );
        match &self.trouble {
            _ if by_hand => "Let go to close it".into(),
            _ if !self.line.is_empty() => "Click the first corner to close it".into(),
            _ if draws => "Drag, or click corner by corner".into(),
            Some(trouble) => trouble.clone(),
            None => String::new(),
        }
    }

    fn object(&self) -> Object {
        let shape = Shape::Made(Arc::clone(&self.form));
        Object::new(shape, self.called(), self.color)
    }

    fn called(&self) -> String {
        let name: String = self.name.trim().chars().take(80).collect();
        if name.is_empty() {
            NAMELESS.into()
        } else {
            name
        }
    }

    /// The shape standing on the floor, and someone beside it, to see how large it is.
    pub fn scene(&self) -> Scene3d {
        let mut project = Project::default();
        // What is refused would only be missing in the picture.
        let _ = project.add(self.object());
        if self.prints || self.drawn.is_some() {
            return project.document().scene(0.0, self.seen());
        }
        let mut someone = figure("Someone", SOMEONE);
        if let Some((body, _)) = someone.first_mut() {
            *body = body.clone().at(body.position.at(0.0) + self.beside());
        }
        for (part, _) in &mut someone {
            part.color = SOMEONE;
        }
        let _ = project.add_group(someone);
        project.document().scene(0.0, self.seen())
    }

    /// Where someone stands to compare it with.
    fn beside(&self) -> Vec3 {
        let size = self.form.size();
        Vec3::X * (-size.x * 0.5 - 0.6)
    }

    fn seen(&self) -> OrbitCamera {
        let size = self.form.size();
        // All of someone would leave next to nothing for something small.
        let share = if self.prints || self.drawn.is_some() {
            0.0
        } else {
            ((size.max_element() - 0.3) / 0.5).clamp(0.0, 1.0)
        };
        let all = size.max(Vec3::new(size.x + 1.1, 2.0, size.z));
        let (shown, middle) = (size.lerp(all, share), self.beside() * 0.3);
        OrbitCamera {
            target: (middle * share).with_y(shown.y * 0.5),
            distance: shown.length().max(0.05) * self.away,
            ..self.camera
        }
    }

    /// What is done from here on is one step to undo.
    fn begin(&mut self) {
        self.was.get_or_insert_with(|| self.sketch.clone());
    }

    fn commit(&mut self) {
        if let Some(was) = self.was.take().filter(|was| *was != self.sketch) {
            self.undo.push(was);
            self.redo.clear();
        }
    }

    /// The sketch was changed.
    fn make(&mut self) {
        let (form, trouble) = match &mut self.drawn {
            Some(drawn) => drawn.make(&self.sketch),
            None => match Form::new(self.sketch.clone()) {
                Ok(form) => (Some(Arc::new(form)), None),
                Err(trouble) => (None, Some(trouble.to_string())),
            },
        };
        self.trouble = trouble;
        if let Some(form) = form.filter(|form| *form != self.form) {
            self.form = form;
        }
        let lines = board::lines(&self.sketch);
        self.picked = self.picked.filter(|(line, corner)| {
            let corners = lines.get(*line).map(|line| line.len());
            corners.is_some_and(|count| corner.is_none_or(|corner| corner < count))
        });
    }

    fn change(&mut self, change: impl FnOnce(&mut Sketch)) {
        self.begin();
        change(&mut self.sketch);
        self.make();
    }

    fn let_go(&mut self) {
        self.hold = None;
        self.commit();
        // What it is drawn on says how large the board is.
        if self.drawn.is_none() && !self.sight.holds(&self.sketch) {
            self.look_at_all();
        }
    }

    /// Put back what the pointer or a slider is changing. Whether there was anything.
    fn give_up(&mut self) -> bool {
        let had = self.hold.take().is_some() | !self.line.is_empty();
        self.line.clear();
        let Some(was) = self.was.take() else {
            return had;
        };
        self.sketch = was;
        self.make();
        true
    }

    fn step_back(&mut self) {
        if self.give_up() {
            return;
        }
        if let Some(was) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.sketch, was));
            self.make();
        }
    }

    fn step_forward(&mut self) {
        self.give_up();
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.sketch, next));
            self.make();
        }
    }

    fn escape(&mut self) {
        if self.give_up() {
            return;
        }
        if self.tool != BoardTool::Change {
            self.tool = BoardTool::Change;
        } else {
            self.picked = None;
        }
    }

    /// `stencil`, a few centimetres large when it is for something to print.
    fn outline(&self, stencil: Stencil) -> Vec<Corner> {
        if let Some(drawn) = &self.drawn {
            drawn.outline(stencil)
        } else if self.prints {
            stencil.larger(PRINTED)
        } else {
            stencil.outline()
        }
    }

    fn start(&mut self, stencil: Stencil) {
        self.line.clear();
        let outline = self.outline(stencil);
        self.change(|sketch| {
            (sketch.outline, sketch.holes) = (outline, Vec::new());
        });
        self.picked = None;
        self.tool = BoardTool::Change;
        self.let_go();
        self.look_at_all();
        if !self.named {
            self.name = stencil.name().into();
        }
    }

    fn set_make(&mut self, make: Make) {
        // Nothing was drawn yet, so this is what the first outline is for.
        let spins = |make| make == Make::Spun;
        let is_first = self.from.is_none() && self.undo.is_empty();
        let other = is_first && spins(make) != spins(self.sketch.make);
        let first = self.outline(Stencil::first(make));
        self.change(|sketch| {
            sketch.make = make;
            if other {
                sketch.outline = first;
            }
        });
        if other && !self.named {
            self.name = Stencil::first(make).name().into();
        }
        self.let_go();
        self.look_at_all();
        if other {
            // It is still only what it starts with.
            self.undo.clear();
        }
    }

    /// How round what is picked is.
    fn round(&self) -> f32 {
        let lines = board::lines(&self.sketch);
        match self.picked {
            Some((line, Some(corner))) => lines[line][corner].round,
            Some((line, None)) => mean(lines[line].iter()),
            None => mean(lines.into_iter().flatten()),
        }
    }

    fn set_round(&mut self, round: f32) {
        let picked = self.picked;
        self.change(|sketch| {
            for (index, line) in board::lines_mut(sketch).into_iter().enumerate() {
                for (at, corner) in line.iter_mut().enumerate() {
                    let is_it = picked
                        .is_none_or(|(line, one)| line == index && one.is_none_or(|one| one == at));
                    if is_it {
                        corner.round = round.clamp(0.0, 1.0);
                    }
                }
            }
        });
    }

    /// Whether [`MakeAct::Remove`] has something to take out.
    fn can_remove(&self) -> Option<&'static str> {
        let (line, corner) = self.picked?;
        let corners = board::lines(&self.sketch).get(line)?.len();
        match corner {
            Some(_) if corners > 3 => Some("Remove this corner"),
            _ if line > 0 => Some("Remove this hole"),
            _ => None,
        }
    }

    fn remove(&mut self) {
        if self.can_remove().is_none() {
            return;
        }
        let Some((line, corner)) = self.picked.take() else {
            return;
        };
        // The pointer can still be on it.
        self.hold = None;
        self.change(|sketch| {
            let corners = &mut board::lines_mut(sketch)[line];
            match corner {
                Some(corner) if corners.len() > 3 => {
                    corners.remove(corner);
                }
                _ => {
                    sketch.holes.remove(line - 1);
                }
            }
        });
        self.commit();
    }

    /// The line that was drawn becomes the outline, or a hole.
    fn finish_line(&mut self) {
        let hold = self.hold.take();
        let by_hand = matches!(hold, Some(Hold::Line { moved: true, .. }));
        let line = std::mem::take(&mut self.line);
        if line.len() < 2 {
            return;
        }
        let spun = self.sketch.make == Make::Spun && self.tool == BoardTool::Outline;
        let corners = board::closed(&line, by_hand, spun, self.sight.reach);
        if corners.len() < 3 {
            return;
        }
        let is_hole = self.tool == BoardTool::Hole;
        self.change(|sketch| {
            if is_hole {
                sketch.holes.push(corners);
            } else {
                (sketch.outline, sketch.holes) = (corners, Vec::new());
            }
        });
        self.picked = is_hole.then_some((self.sketch.holes.len(), None));
        self.tool = BoardTool::Change;
        if !(is_hole || self.named) {
            self.name = NAMELESS.into();
        }
        self.let_go();
    }

    /// The pointer on the board. `free` is when nothing goes in steps.
    fn point(&mut self, event: PointerEvent, free: bool) {
        let board = Board::new(self.sight, event.size);
        let here = board.from(event.at);
        let sight = self.sight;
        let guide = self.drawn.iter().flat_map(|drawn| &drawn.guide);
        let corners = guide.flat_map(|line| [line.first(), line.last()]);
        let corners: Vec<[f32; 2]> = corners.flatten().copied().collect();
        // Corners of what is there come first.
        let near = |at: [f32; 2]| {
            let far = |corner: &&[f32; 2]| board::far(**corner, at);
            let corner = corners.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
            let corner = corner.filter(|corner| far(corner) * board.times < board::CORNER);
            match corner {
                _ if free => at,
                Some(corner) => *corner,
                None => sight.snapped(at),
            }
        };
        match event.kind {
            PointerKind::Hover => self.over = Some(event.at),
            PointerKind::Scroll([_, y]) => self.sight.zoom((-y * 0.002).exp()),
            PointerKind::Press if event.button != PointerButton::Left => {
                self.let_go();
                self.hold = Some(Hold::Slide(event.at));
            }
            PointerKind::Press => {
                self.commit();
                self.last = event.at;
                self.over = None;
                match self.tool {
                    BoardTool::Change => self.take(event.at, board),
                    BoardTool::Round | BoardTool::Square => {
                        self.begin();
                        let from = near(here);
                        self.hold = Some(Hold::Hole { from });
                        self.cut(from, self.sight.reach * HOLE);
                    }
                    BoardTool::Outline | BoardTool::Hole => {
                        let ends = |at: &[f32; 2]| board::far(board.to(*at), event.at) < board::DOT;
                        let count = self.line.len();
                        if count > 2 && (ends(&self.line[0]) || ends(&self.line[count - 1])) {
                            return self.finish_line();
                        }
                        let at = near(here);
                        if self.line.last() != Some(&at) {
                            self.line.push(at);
                        }
                        self.hold = Some(Hold::Line {
                            before: count,
                            moved: false,
                        });
                    }
                }
            }
            PointerKind::Drag => {
                let last = self.last;
                match &mut self.hold {
                    Some(Hold::Slide(last)) => {
                        let by = [event.at[0] - last[0], event.at[1] - last[1]];
                        *last = event.at;
                        self.sight.slide(by, board.times);
                    }
                    Some(Hold::Line { moved, .. }) => {
                        *moved |= board::far(event.at, last) >= CLICK;
                        if *moved {
                            self.line.push(here);
                        }
                    }
                    Some(Hold::Corner { at, off }) => {
                        let ([line, corner], off) = (*at, *off);
                        let to = near([here[0] + off[0], here[1] + off[1]]);
                        self.change(|sketch| board::lines_mut(sketch)[line][corner].at = to);
                    }
                    Some(Hold::All { line, from, was }) => {
                        let by = near([here[0] - from[0], here[1] - from[1]]);
                        let (line, mut sketch) = (*line, was.clone());
                        for (index, corners) in
                            board::lines_mut(&mut sketch).into_iter().enumerate()
                        {
                            if line == 0 || line == index {
                                for corner in corners {
                                    corner.at = [corner.at[0] + by[0], corner.at[1] + by[1]];
                                }
                            }
                        }
                        self.change(|now| *now = sketch);
                    }
                    Some(Hold::Hole { from }) => {
                        let from = *from;
                        if board::far(event.at, last) >= CLICK {
                            let to = near(here);
                            let half = (to[0] - from[0]).abs().max((to[1] - from[1]).abs());
                            if half > 0.0 {
                                self.cut(from, half);
                            }
                        }
                    }
                    None => {}
                }
            }
            PointerKind::Release => match self.hold {
                Some(Hold::Line {
                    before: 0,
                    moved: true,
                }) => self.finish_line(),
                // Something straight, between clicks.
                Some(Hold::Line {
                    before,
                    moved: true,
                }) => {
                    self.line.truncate(before);
                    self.line.push(near(here));
                    self.hold = None;
                }
                Some(Hold::Line { .. }) => self.hold = None,
                Some(Hold::Hole { .. }) => {
                    self.tool = BoardTool::Change;
                    self.let_go();
                }
                Some(Hold::Slide(_)) => self.hold = None,
                _ => self.let_go(),
            },
        }
    }

    /// Have the hole that is being cut reach `half` from its middle.
    fn cut(&mut self, middle: [f32; 2], half: f32) {
        let round = self.tool == BoardTool::Round;
        let hole = stencil::square(middle, half, if round { 1.0 } else { 0.0 });
        let before = self.was.as_ref().map_or(0, |was| was.holes.len());
        self.change(|sketch| {
            sketch.holes.truncate(before);
            sketch.holes.push(hole);
        });
        self.picked = Some((before + 1, None));
    }

    /// Take hold of what is under `at`.
    fn take(&mut self, at: [f32; 2], board: Board) {
        let here = board.from(at);
        let hold = |corner: [f32; 2]| [corner[0] - here[0], corner[1] - here[1]];
        self.picked = None;
        self.hold = match board.under(&self.sketch, at) {
            Some(Under::Corner([line, corner])) => {
                self.picked = Some((line, Some(corner)));
                let own = board::lines(&self.sketch)[line][corner].at;
                self.begin();
                Some(Hold::Corner {
                    at: [line, corner],
                    off: hold(own),
                })
            }
            Some(Under::Side([line, after], on)) => {
                let corner = after + 1;
                self.change(|sketch| {
                    board::lines_mut(sketch)[line].insert(corner, Corner::sharp(on));
                });
                self.picked = Some((line, Some(corner)));
                Some(Hold::Corner {
                    at: [line, corner],
                    off: hold(on),
                })
            }
            Some(Under::Inside(line)) => {
                self.picked = (line > 0).then_some((line, None));
                self.begin();
                Some(Hold::All {
                    line,
                    from: here,
                    was: self.sketch.clone(),
                })
            }
            None => None,
        };
    }

    fn turn(&mut self, event: PointerEvent) {
        match event.kind {
            PointerKind::Press => self.last = event.at,
            PointerKind::Drag => {
                let by = [event.at[0] - self.last[0], event.at[1] - self.last[1]];
                self.last = event.at;
                self.camera.orbit(-by[0] * ORBIT, by[1] * ORBIT);
            }
            PointerKind::Scroll([_, y]) => {
                self.away = (self.away * (-y * 0.002).exp()).clamp(1.0, 8.0);
            }
            PointerKind::Hover | PointerKind::Release => {}
        }
    }
}

fn mean<'a>(corners: impl Iterator<Item = &'a Corner>) -> f32 {
    let (sum, count) = corners.fold((0.0, 0.0), |(sum, n), c| (sum + c.round, n + 1.0));
    sum / f32::max(count, 1.0)
}

impl Editor {
    /// Start a shape of its own.
    pub(crate) fn make_shape(&mut self) {
        let first = Stencil::first(Make::Standing);
        let prints = self.prints();
        let sketch = Sketch {
            outline: first.larger(if prints { PRINTED } else { 1.0 }),
            holes: Vec::new(),
            // What is flat is printed lying down.
            make: if prints { Make::Lying } else { Make::Standing },
            thick: 0.3,
            soft: 0.0,
        };
        self.pause();
        self.maker = Maker::new(first.name(), sketch, self.next_color(), None);
        self.measure_shape();
    }

    /// Change the shape of the selected object, and of all that are the same.
    pub(crate) fn change_shape(&mut self) {
        let Some(object) = self.object() else {
            return;
        };
        let Some(form) = object.form().cloned() else {
            return;
        };
        let Some(sketch) = form.sketch().cloned() else {
            return;
        };
        let (name, color) = (object.name.clone(), object.color);
        let kept = self.kept_as(&form);
        let kept = kept.map(|at| self.document().kept()[at].name.clone());
        self.pause();
        self.maker = Maker::new(&kept.unwrap_or(name), sketch, color, Some(form));
        self.measure_shape();
    }

    fn measure_shape(&mut self) {
        let prints = self.prints();
        if let Some(maker) = &mut self.maker {
            maker.prints = prints;
        }
    }

    /// Change a shape that was put away, wherever it is used.
    pub(crate) fn change_kept(&mut self, index: usize) {
        let Some(kept) = self.my_shapes().nth(index).cloned() else {
            return;
        };
        let Some(form) = kept.form().cloned() else {
            return;
        };
        let Some(sketch) = form.sketch().cloned() else {
            return;
        };
        let own = kept.what().document().objects().first();
        let color = own.map_or(Color::WHITE, |object| object.color);
        let brought = self.also_keep(&kept).is_some();
        self.pause();
        self.maker = Maker::new(&kept.name, sketch, color, Some(form));
        if let Some(maker) = &mut self.maker {
            maker.brought = brought.then_some(kept);
        }
        self.measure_shape();
    }

    /// Which of those that were put away has `form`.
    fn kept_as(&self, form: &Arc<Form>) -> Option<usize> {
        let mut kept = self.document().kept().iter();
        kept.position(|kept| kept.form() == Some(form))
    }

    /// Do something while a shape is made.
    pub(crate) fn maker_act(&mut self, act: Act) {
        let held = self.level.held;
        self.status.clear();
        let Some(maker) = &mut self.maker else {
            return;
        };
        let is_over = |event: &PointerEvent| event.kind == PointerKind::Hover;
        let asked = match &act {
            Act::Shape(MakeAct::Board(event) | MakeAct::Turn(event)) if is_over(event) => {
                maker.leaving
            }
            Act::Shape(MakeAct::Picture(_, event)) if is_over(event) => maker.leaving,
            _ => std::mem::take(&mut maker.leaving),
        };
        match act {
            Act::Undo => maker.step_back(),
            Act::Redo => maker.step_forward(),
            Act::Cancel if asked => {}
            Act::Cancel => maker.escape(),
            Act::Delete => maker.remove(),
            Act::LetGo => maker.let_go(),
            Act::Save => {
                if self.finish_shape(false) {
                    self.save();
                }
            }
            Act::Shape(act) => match act {
                MakeAct::Tool(tool) => {
                    maker.give_up();
                    maker.tool = tool;
                    maker.over = None;
                }
                MakeAct::Board(event) => maker.point(event, held.ctrl || held.super_key),
                MakeAct::Turn(event) => maker.turn(event),
                MakeAct::Start(stencil) => maker.start(stencil),
                MakeAct::Picture(stencil, event) => {
                    if event.kind == PointerKind::Release {
                        maker.start(stencil);
                    }
                }
                MakeAct::Make(make) => maker.set_make(make),
                MakeAct::Thick(thick) => {
                    let ([low, high], step) = maker.thickness();
                    maker.change(|sketch| {
                        let whole = ((thick / step).round() * step).clamp(low, high);
                        sketch.thick = (whole * 1000.0).round() / 1000.0;
                    });
                }
                MakeAct::Through => {
                    let far = maker.thickness().0[1];
                    maker.change(|sketch| sketch.thick = far);
                    maker.let_go();
                }
                MakeAct::Cuts(cuts) => {
                    if let Some(drawn) = &mut maker.drawn {
                        drawn.cuts = Some(cuts);
                    }
                    maker.make();
                }
                MakeAct::Soft(soft) => maker.change(|sketch| sketch.soft = soft.clamp(0.0, 1.0)),
                MakeAct::Round(round) => maker.set_round(round),
                MakeAct::Remove => maker.remove(),
                MakeAct::Finish => maker.finish_line(),
                MakeAct::Name(name) => (maker.name, maker.named) = (name, true),
                MakeAct::Leave if maker.is_changed() && !asked => maker.leaving = true,
                MakeAct::Stay => {}
                MakeAct::Leave => {
                    self.maker = None;
                    self.returned = true;
                }
                MakeAct::Done => {
                    self.finish_shape(false);
                }
                MakeAct::AsNew => {
                    self.finish_shape(true);
                }
            },
            _ => {}
        }
        self.show();
    }

    /// Go back with what was made. `false` when nothing can be made of it.
    fn finish_shape(&mut self, as_new: bool) -> bool {
        let Some(mut maker) = self.maker.take() else {
            return false;
        };
        maker.let_go();
        if !maker.can_be_done() {
            // The window says it when that was to save before it closes.
            self.status = maker.note();
            self.maker = Some(maker);
            return false;
        }
        if let Some(drawn) = &maker.drawn {
            let done = self.finish_drawn(drawn, &maker.sketch);
            if !done {
                self.maker = Some(maker);
            }
            return done;
        }
        let name = maker.called();
        match maker.from.clone().filter(|_| !as_new) {
            Some(from) => {
                let mut edits = Vec::new();
                let brought = maker.brought.clone();
                let kept = match &brought {
                    Some(kept) => Some((self.document().kept().len(), kept)),
                    None => {
                        let at = self.kept_as(&from);
                        at.map(|at| (at, &self.document().kept()[at]))
                    }
                };
                if let Some((at, kept)) = kept {
                    if kept.name != name {
                        edits.push(Edit::RenameKept(at, self.free_in_library(&name)));
                    }
                }
                if from != maker.form {
                    edits.push(Edit::Reshape {
                        from,
                        to: Arc::clone(&maker.form),
                    });
                }
                if !edits.is_empty() {
                    if let Some(kept) = &brought {
                        edits.extend(self.also_keep(kept));
                        edits.rotate_right(1);
                    }
                    if let Err(error) = self.project.edit(Edit::All(edits)) {
                        // What was drawn stays there to be changed.
                        self.report(Err(error));
                        self.maker = Some(maker);
                        return false;
                    }
                    if let Some(kept) = brought {
                        self.shelf.own.brought(kept);
                    }
                }
            }
            None => {
                let mut alone = Project::default();
                let added = alone.add(maker.object());
                let what = added.map(|id| alone.document().as_one(&[id], 0));
                match what {
                    Ok(Some(what)) => {
                        let what = Arc::new(what);
                        let name = Edit::Keep {
                            name: self.free_in_library(&name),
                            what: Arc::clone(&what),
                        };
                        self.put_in(&what, Some(name));
                    }
                    Ok(None) => {}
                    Err(error) => self.report(Err(error)),
                }
            }
        }
        self.returned = true;
        self.shelf.section = Section::Shapes;
        self.follow_shapes(false);
        true
    }

    /// `name`, or the next one with a number that nothing in the library has.
    fn free_in_library(&self, name: &str) -> String {
        let is_free = |name: &String| !self.shelf.own.has(name);
        let numbers = (2..).map(|number| format!("{name} {number}"));
        let mut names = std::iter::once(name.to_owned()).chain(numbers);
        names.find(is_free).unwrap_or_default()
    }

    /// Put `what` where there is room for it, together with `also`.
    pub(crate) fn put_in(&mut self, what: &Arc<Copied>, also: Option<Edit>) {
        self.pause();
        let frame = self.on_frame();
        let [low, high] = what.bounds();
        let to = self.place_for(high - low);
        let paste = Edit::Paste {
            copied: Arc::clone(what),
            by: to - underside(what),
            frame,
        };
        let count = self.document().objects().len();
        self.edit(match also {
            Some(also) => Edit::All(vec![also, paste]),
            None => paste,
        });
        if self.document().objects().len() > count {
            self.select_new(count);
            self.show_place(to);
        }
    }

    /// Whether what is selected can be put into the library.
    pub(crate) fn can_keep(&self) -> bool {
        !self.selection().is_empty() && !self.is_character()
    }

    /// What it would be called there.
    pub(crate) fn keep_name(&self) -> String {
        if let Some(name) = &self.shelf.keep_as {
            return name.clone();
        }
        match self.selection().as_slice() {
            [only] => {
                let object = self.document().object(*only);
                object.map_or_else(String::new, |object| object.name.clone())
            }
            _ => "Group".into(),
        }
    }

    /// Put what is selected into the library, as one thing.
    pub(crate) fn keep_selected(&mut self) {
        self.pause();
        let ids: Vec<ObjectId> = self.selection();
        let Some(what) = self.document().as_one(&ids, self.on_frame()) else {
            return;
        };
        let count = self.document().kept().len();
        self.edit(Edit::Keep {
            name: self.free_in_library(self.keep_name().trim()),
            what: Arc::new(what),
        });
        if let Some(kept) = self.document().kept().get(count) {
            self.status = format!("{} is in My shapes", kept.name);
            self.shelf.section = Section::Shapes;
            self.shelf.keep_as = None;
        }
    }

    #[view]
    pub(crate) fn make_screen(&self, maker: &Maker) -> View<Act> {
        let edits = maker.from.is_some();
        // A shape that isn't in the library has no name there.
        let is_kept = |form: &Arc<Form>| self.kept_as(form).is_some();
        let has_name = maker.drawn.is_none()
            && (maker.brought.is_some() || maker.from.as_ref().is_none_or(is_kept));
        Column {
            instant: true,
            height: Fill,
            align: Stretch,
            style: Style { fill: Canvas },
            bar: Row {
                gap: style::BAR,
                padding: style::BAR,
                align: Center,
                style: Style { fill: Navigation },
                leave: Button(
                    "Cancel",
                    icon = X,
                    variant = Quiet,
                    on_press = Act::Shape(MakeAct::Leave),
                ),
                undo: IconButton(
                    Undo2,
                    label = "Undo",
                    enabled = maker.is_changed(),
                    on_press = Undo,
                ),
                redo: IconButton(
                    Redo2,
                    label = "Redo",
                    enabled = !maker.redo.is_empty(),
                    on_press = Redo,
                ),
                name: if has_name {
                    TextField(
                        "Name",
                        value = maker.name.clone(),
                        width = 200,
                        on_change = |name| Act::Shape(MakeAct::Name(name)),
                        on_submit = |name| Act::Shape(MakeAct::Name(name)),
                    )
                },
                // However long a message is, the bar stays as it is.
                message: Row {
                    height: 34,
                    align: Center,
                    note: Text(
                        if self.status.is_empty() {
                            maker.note()
                        } else {
                            self.status.clone()
                        },
                        role = Label,
                    ),
                },
                right: Row {
                    gap: style::BAR,
                    justify: End,
                    align: Center,
                    as_new: if edits {
                        Button(
                            "Save as a new one",
                            enabled = maker.can_be_done(),
                            on_press = Act::Shape(MakeAct::AsNew),
                        )
                    },
                    done: Button(
                        "Done",
                        icon = Check,
                        variant = Primary,
                        enabled = maker.can_be_done(),
                        on_press = Act::Shape(MakeAct::Done),
                    ),
                },
            },
            leaving: if maker.leaving {
                Row {
                    gap: style::BAR,
                    padding: style::BAR,
                    align: Center,
                    style: Style { fill: Navigation },
                    ask: Text("Throw away what you drew?", role = Label),
                    stay: Button(
                        "Keep drawing",
                        variant = Primary,
                        on_press = Act::Shape(MakeAct::Stay),
                    ),
                    leave: Button("Throw it away", on_press = Act::Shape(MakeAct::Leave)),
                }
            },
            middle: Row {
                height: Fill,
                align: Stretch,
                options: self.make_options(maker),
                center: Column {
                    height: Fill,
                    align: Stretch,
                    tools: self.board_tools(maker),
                    board: self.board(maker),
                },
                shown: Column {
                    width: 380,
                    height: Fill,
                    align: Stretch,
                    viewport: Canvas(
                        "What it looks like",
                        effect = VIEWPORT_EFFECT,
                        on_pointer = |event| Act::Shape(MakeAct::Turn(event)),
                    ),
                },
            },
        }
    }

    #[view]
    fn make_options(&self, maker: &Maker) -> View<Act> {
        let sketch = &maker.sketch;
        let is_thick = sketch.make != Make::Spun;
        let cuts = maker.drawn.as_ref().and_then(|drawn| drawn.cuts);
        let word = if cuts.is_some() { "Depth" } else { "Thickness" };
        let thick = if maker.prints {
            format!("{word} {:.1} mm", sketch.thick * Printer::UNIT)
        } else {
            format!("{word} {:.2}", sketch.thick)
        };
        let ([thinnest, thickest], _) = maker.thickness();
        let one = matches!(maker.picked, Some((_, Some(_))));
        let round = match maker.picked {
            Some((_, Some(_))) => "Round this corner",
            Some(_) => "Round this hole",
            None => "Round all corners",
        };
        let starts = Stencil::fitting(sketch.make);
        Scroll {
            width: 222,
            height: Fill,
            padding: style::PANEL,
            gap: style::WIDE,
            style: Style { fill: Navigation },
            cuts: if let Some(cuts) = cuts {
                Column {
                    gap: style::TIGHT,
                    cut: Button(
                        "Cut in",
                        icon = Scissors,
                        variant = if cuts { Secondary } else { Quiet },
                        on_press = Act::Shape(MakeAct::Cuts(true)),
                    ),
                    add: Button(
                        "Stand out",
                        icon = Plus,
                        variant = if cuts { Quiet } else { Secondary },
                        on_press = Act::Shape(MakeAct::Cuts(false)),
                    ),
                }
            },
            make: if maker.drawn.is_none() {
                Column {
                    gap: style::TIGHT,
                    title: Text("Make it solid", role = Label),
                    how: for (name, make, hint) in MAKES {
                        Button(
                            name,
                            key = name,
                            tooltip = hint,
                            variant = if sketch.make == make {
                                Secondary
                            } else {
                                Quiet
                            },
                            on_press = Act::Shape(MakeAct::Make(make)),
                        )
                    },
                }
            },
            thick: if is_thick {
                Column {
                    title: Text(thick, role = Label),
                    slider: Slider(
                        "Thickness",
                        value = sketch.thick,
                        min = thinnest,
                        max = thickest,
                        step = (thickest - thinnest) / 100.0,
                        show_label = false,
                        on_change = |to| Act::Shape(MakeAct::Thick(to as f32)),
                        on_release = LetGo,
                    ),
                    through: if cuts == Some(true) {
                        Button(
                            "All the way through",
                            variant = Quiet,
                            on_press = Act::Shape(MakeAct::Through),
                        )
                    },
                }
            },
            soft: if is_thick && maker.drawn.is_none() {
                Column {
                    title: Text("Soft edges", role = Label),
                    slider: Slider(
                        "Soft edges",
                        value = sketch.soft,
                        max = 1,
                        step = 0.01,
                        show_label = false,
                        on_change = |to| Act::Shape(MakeAct::Soft(to as f32)),
                        on_release = LetGo,
                    ),
                    limit: if !maker.is_soft_enough() {
                        Text("No room for softer edges", role = Caption)
                    },
                }
            },
            corner: Column {
                gap: style::SMALL,
                title: Text(round, role = Label),
                slider: Slider(
                    "Round",
                    value = maker.round(),
                    max = 1,
                    step = 0.01,
                    show_label = false,
                    on_change = |to| Act::Shape(MakeAct::Round(to as f32)),
                    on_release = LetGo,
                ),
                remove: if let Some(what) = maker.can_remove() {
                    Button(
                        what,
                        icon = Trash2,
                        variant = Quiet,
                        tooltip = if one { "Key Delete" } else { "" },
                        on_press = Act::Shape(MakeAct::Remove),
                    )
                },
            },
            start: Column {
                gap: style::SMALL,
                title: Text("Start again from", role = Label),
                rows: for (at, stencils) in starts.chunks(3).enumerate() {
                    Row {
                        key: at,
                        gap: style::SMALL,
                        stencil: for stencil in stencils.iter().copied() {
                            Column {
                                key: stencil.name(),
                                width: 64,
                                align: Center,
                                gap: style::TIGHT,
                                picture: Canvas(
                                    "Picture of {stencil.name()}",
                                    width = Size::Px(64.0),
                                    height = Size::Px(50.0),
                                    draw = move |world, canvas, size| {
                                        style::card(world, canvas, size);
                                        stencil::draw(world, canvas, size, stencil);
                                    },
                                    on_pointer = move |event: PointerEvent| {
                                        Act::Shape(MakeAct::Picture(stencil, event))
                                    },
                                ),
                                begin: Button(
                                    stencil.name(),
                                    variant = Quiet,
                                    on_press = Act::Shape(MakeAct::Start(stencil)),
                                ),
                            }
                        },
                    }
                },
            },
        }
    }

    #[view]
    fn board_tools(&self, maker: &Maker) -> View<Act> {
        let size = match maker.drawn {
            Some(_) => board::size(&maker.sketch),
            None => maker.form.size(),
        };
        let (other, way) = match maker.sketch.make {
            Make::Lying => (size.z, "deep"),
            _ => (size.y, "high"),
        };
        let size = if maker.prints {
            let [wide, other] = [size.x, other].map(|side| side * Printer::UNIT);
            format!("{wide:.0} × {other:.0} mm")
        } else {
            format!("{:.1} wide, {other:.1} {way}", size.x)
        };
        Row {
            gap: style::TIGHT,
            padding: style::SMALL,
            align: Center,
            style: Style { fill: Content },
            tool: for (name, icon, hint, tool) in TOOLS {
                Button(
                    name,
                    key = name,
                    icon = icon,
                    tooltip = hint,
                    variant = if maker.tool == tool { Secondary } else { Quiet },
                    on_press = Act::Shape(MakeAct::Tool(tool)),
                )
            },
            rest: Row {
                justify: End,
                size: Text(size, role = Caption),
            },
        }
    }

    #[view]
    fn board(&self, maker: &Maker) -> View<Act> {
        let shown = board::Shown {
            sight: maker.sight,
            sketch: maker.sketch.clone(),
            guide: maker
                .drawn
                .as_ref()
                .map_or_else(Vec::new, |drawn| drawn.guide.clone()),
            is_wrong: maker.trouble.is_some(),
            picked: maker.picked,
            line: maker.line.clone(),
            over: maker.over,
            changes: maker.tool == BoardTool::Change,
            held: maker.hold.is_some(),
        };
        Canvas(
            "Board",
            draw = move |world, canvas, size| board::draw(world, canvas, size, &shown),
            on_pointer = |event| Act::Shape(MakeAct::Board(event)),
        )
    }
}

/// The middle of the underside of `what`.
pub(crate) fn underside(what: &Copied) -> Vec3 {
    let [low, high] = what.bounds();
    ((low + high) * 0.5).with_y(low.y)
}
