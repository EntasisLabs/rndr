//! The board that an outline is drawn on.

use rndr_core::{Color, World};
use rndr_motion::glam::Vec3;
use rndr_motion::{Corner, Make, Sketch};
use rndr_paint::{Canvas, Cap, FillRule, Path, Stroke};
use rndr_ui::{Token, UiTheme};

use crate::sun::circle;

/// How far from a corner the pointer still has it, and from a line.
pub const DOT: f32 = 10.0;
const LINE: f32 = 7.0;
/// And from a corner of what is drawn on.
pub const CORNER: f32 = 7.0;
/// Lines closer to each other than this only look busy.
const GAP: f32 = 9.0;
/// How far a line drawn by hand may be from the corners it is made of, in points.
const SHAKE: f32 = 0.012;

/// The part of the board that shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    middle: [f32; 2],
    /// From there to the nearest edge.
    pub reach: f32,
}

impl Sight {
    /// All of `sketch` and some room.
    pub fn around(sketch: &Sketch) -> Self {
        let [low, high] = bounds(sketch);
        let [wide, high_] = [0, 1].map(|way| (high[way] - low[way]) * 0.5);
        Self {
            middle: [0, 1].map(|way| (low[way] + high[way]) * 0.5),
            reach: (wide.max(high_) * 1.35).clamp(0.2, 120.0),
        }
    }

    /// The same with what it is drawn on.
    pub fn with(sketch: &Sketch, guide: &[Vec<[f32; 2]>]) -> Self {
        let mut all = sketch.clone();
        let guide = guide.iter().flatten().map(|at| Corner::sharp(*at));
        all.outline.extend(guide);
        Self::around(&all)
    }

    /// Whether all of it shows, and isn't tiny.
    pub fn holds(self, sketch: &Sketch) -> bool {
        let [low, high] = bounds(sketch);
        let is_in = |way: usize| {
            low[way] >= self.middle[way] - self.reach && high[way] <= self.middle[way] + self.reach
        };
        let largest = (high[0] - low[0]).max(high[1] - low[1]);
        is_in(0) && is_in(1) && largest > self.reach * 0.3
    }

    pub fn zoom(&mut self, times: f32) {
        self.reach = (self.reach * times).clamp(0.1, 120.0);
    }

    pub fn slide(&mut self, by: [f32; 2], times: f32) {
        self.middle = [
            self.middle[0] - by[0] / times,
            self.middle[1] + by[1] / times,
        ];
    }

    fn step(self) -> f32 {
        let steps = [0.02, 0.05, 0.1, 0.5, 1.0, 5.0];
        let fits = steps.iter().find(|step| self.reach / *step <= 25.0);
        fits.copied().unwrap_or(10.0)
    }

    /// The nearest place where two lines of the board cross.
    pub fn snapped(self, at: [f32; 2]) -> [f32; 2] {
        // Sixths would be there after a division.
        let times = 1.0 / self.step();
        at.map(|v| (v * times).round() / times)
    }
}

/// The corners on the left and right, and at the top and bottom. A spun one is on both
/// sides of the middle.
fn bounds(sketch: &Sketch) -> [[f32; 2]; 2] {
    let all = lines(sketch).into_iter().flatten().map(|c| c.at);
    let spun = sketch.make == Make::Spun;
    let mut ends = [[f32::INFINITY; 2], [f32::NEG_INFINITY; 2]];
    for at in all {
        let other = if spun { -at[0] } else { at[0] };
        for at in [at, [other, at[1]]] {
            for way in 0..2 {
                ends[0][way] = ends[0][way].min(at[way]);
                ends[1][way] = ends[1][way].max(at[way]);
            }
        }
    }
    ends
}

/// How wide and high it is.
pub fn size(sketch: &Sketch) -> Vec3 {
    let [low, high] = bounds(sketch);
    Vec3::new(high[0] - low[0], high[1] - low[1], 0.0)
}

/// The outline, and then the holes.
pub fn lines(sketch: &Sketch) -> Vec<&Vec<Corner>> {
    std::iter::once(&sketch.outline)
        .chain(&sketch.holes)
        .collect()
}

pub fn lines_mut(sketch: &mut Sketch) -> Vec<&mut Vec<Corner>> {
    std::iter::once(&mut sketch.outline)
        .chain(&mut sketch.holes)
        .collect()
}

/// `corners` with their bends.
pub fn bent(corners: &[Corner]) -> Vec<[f32; 2]> {
    let sketch = Sketch {
        outline: corners.to_vec(),
        holes: Vec::new(),
        make: Make::Standing,
        thick: 1.0,
        soft: 0.0,
    };
    sketch.lines().swap_remove(0)
}

pub fn far(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The place between `a` and `b` that is nearest to `at`.
fn nearest(at: [f32; 2], [a, b]: [[f32; 2]; 2]) -> [f32; 2] {
    let along = [b[0] - a[0], b[1] - a[1]];
    let long = (along[0] * along[0] + along[1] * along[1]).max(1e-12);
    let share = ((at[0] - a[0]) * along[0] + (at[1] - a[1]) * along[1]) / long;
    let share = share.clamp(0.0, 1.0);
    [a[0] + along[0] * share, a[1] + along[1] * share]
}

/// The sides of a line that ends where it starts.
fn sides(points: &[[f32; 2]]) -> impl Iterator<Item = [[f32; 2]; 2]> + '_ {
    let next = points.iter().cycle().skip(1);
    points.iter().zip(next).map(|(a, b)| [*a, *b])
}

fn is_in(points: &[[f32; 2]], at: [f32; 2]) -> bool {
    let crossed = sides(points).filter(|[a, b]| {
        let above = (a[1] > at[1]) != (b[1] > at[1]);
        above && at[0] < a[0] + (at[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
    });
    crossed.count() % 2 == 1
}

/// What the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Under {
    /// A corner of a line, or its bend.
    Corner([usize; 2]),
    /// The side after a corner, and where on it.
    Side([usize; 2], [f32; 2]),
    /// Inside of a hole, or of the outline.
    Inside(usize),
}

/// Where places of the sketch are on screen.
#[derive(Clone, Copy, Debug)]
pub struct Board {
    sight: Sight,
    size: [f32; 2],
    /// Points for one unit.
    pub times: f32,
}

impl Board {
    pub fn new(sight: Sight, size: [f32; 2]) -> Self {
        let times = size[0].min(size[1]).max(1.0) * 0.5 / sight.reach;
        Self { sight, size, times }
    }

    pub fn to(self, at: [f32; 2]) -> [f32; 2] {
        [
            self.size[0] * 0.5 + (at[0] - self.sight.middle[0]) * self.times,
            self.size[1] * 0.5 - (at[1] - self.sight.middle[1]) * self.times,
        ]
    }

    pub fn from(self, at: [f32; 2]) -> [f32; 2] {
        [
            (at[0] - self.size[0] * 0.5) / self.times + self.sight.middle[0],
            (self.size[1] * 0.5 - at[1]) / self.times + self.sight.middle[1],
        ]
    }

    /// What is under `at` on screen.
    pub fn under(self, sketch: &Sketch, at: [f32; 2]) -> Option<Under> {
        let here = self.from(at);
        let all = lines(sketch);
        let corners = all.iter().enumerate().flat_map(|(line, corners)| {
            let own = corners.iter().enumerate();
            own.map(move |(at, corner)| ([line, at], corner.at))
        });
        let near = |reach: f32, off: &f32| *off * self.times <= reach;
        let dot = corners
            .clone()
            .map(|(which, corner)| (which, far(corner, here)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((which, _)) = dot.filter(|(_, off)| near(DOT, off)) {
            return Some(Under::Corner(which));
        }
        let bent = sketch.lines();
        let on_line = bent
            .iter()
            .enumerate()
            .flat_map(|(line, points)| sides(points).map(move |side| (line, nearest(here, side))))
            .min_by(|a, b| far(a.1, here).total_cmp(&far(b.1, here)));
        if let Some((line, on)) = on_line.filter(|(_, on)| near(LINE, &far(*on, here))) {
            // Where it is straight, a corner can go in. A bend belongs to its corner.
            let own: Vec<[f32; 2]> = all[line].iter().map(|c| c.at).collect();
            let straight = sides(&own)
                .enumerate()
                .map(|(after, side)| (after, far(nearest(on, side), on)))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let close = |off: f32| off * self.times < 0.5;
            if let Some((after, _)) = straight.filter(|(_, off)| close(*off)) {
                return Some(Under::Side([line, after], on));
            }
            let own = corners.filter(|(which, _)| which[0] == line);
            let nearest = own.min_by(|a, b| far(a.1, on).total_cmp(&far(b.1, on)));
            return nearest.map(|(which, _)| Under::Corner(which));
        }
        let inside = |line: &usize| is_in(&bent[*line], here);
        (0..bent.len()).rev().find(inside).map(Under::Inside)
    }
}

/// The corners of a line that was drawn, once it is closed. `spun` closes one that goes
/// down one side along the middle. One that isn't drawn `by_hand` has the corners that
/// were clicked.
pub fn closed(line: &[[f32; 2]], by_hand: bool, spun: bool, reach: f32) -> Vec<Corner> {
    let mut line = line.to_vec();
    line.dedup();
    let long: f32 = line.windows(2).map(|w| far(w[0], w[1])).sum();
    let mut points = if by_hand {
        simpler(&line, reach * SHAKE)
    } else {
        line
    };
    let (Some(first), Some(last)) = (points.first().copied(), points.last().copied()) else {
        return Vec::new();
    };
    let gap = far(first, last);
    let mut middle = Vec::new();
    if spun && gap > long * 0.25 {
        // The side of something, from the top to the bottom.
        let near = |at: [f32; 2]| at[0].abs() < reach * 0.12;
        if near(last) {
            points.pop();
        }
        if near(first) {
            points.remove(0);
        }
        middle = vec![[0.0, last[1]], [0.0, first[1]]];
    } else if by_hand && gap < reach * 0.1 && points.len() > 3 {
        points.pop();
    }
    let count = points.len();
    points.extend(middle);
    let all = points.len();
    let corner = |at: usize| {
        let [before, here, after] = [at + all - 1, at, at + 1].map(|i| points[i % all]);
        let turn = |a: [f32; 2], b: [f32; 2]| (b[1] - a[1]).atan2(b[0] - a[0]);
        let off = (turn(here, after) - turn(before, here)).abs();
        let off = off.min(std::f32::consts::TAU - off);
        // By hand a sharp corner is meant, and a slight one is part of a bend.
        let is_bend = by_hand && at < count && off < 1.1;
        Corner {
            at: here.map(|v| (v * 1000.0).round() / 1000.0),
            round: if is_bend { 1.0 } else { 0.0 },
        }
    };
    let mut corners: Vec<Corner> = (0..all).map(corner).collect();
    corners.dedup_by(|a, b| far(a.at, b.at) < reach * 0.004);
    corners
}

/// The fewest points of a line that it stays within `close` of.
fn simpler(line: &[[f32; 2]], close: f32) -> Vec<[f32; 2]> {
    let (Some(first), Some(last)) = (line.first(), line.last()) else {
        return Vec::new();
    };
    // A closed one has no length from end to end.
    let off = |at: &[f32; 2]| far(nearest(*at, [*first, *last]), *at);
    let inner = line.iter().enumerate().skip(1).take(line.len().max(2) - 2);
    let farthest = inner.max_by(|a, b| off(a.1).total_cmp(&off(b.1)));
    match farthest.filter(|(_, at)| off(at) > close) {
        Some((at, _)) => {
            let mut all = simpler(&line[..=at], close);
            all.pop();
            all.extend(simpler(&line[at..], close));
            all
        }
        None => vec![*first, *last],
    }
}

/// What the board shows.
pub struct Shown {
    pub sight: Sight,
    pub sketch: Sketch,
    /// The lines of what it is drawn on.
    pub guide: Vec<Vec<[f32; 2]>>,
    /// Nothing can be made of it.
    pub is_wrong: bool,
    pub picked: Option<(usize, Option<usize>)>,
    pub line: Vec<[f32; 2]>,
    pub over: Option<[f32; 2]>,
    /// The pointer pulls on what is there.
    pub changes: bool,
    pub held: bool,
}

fn grid(canvas: &mut Canvas, board: Board, size: [f32; 2], ink: Color, strong: Color) {
    let step = board.sight.step();
    let (low, high) = (board.from([0.0, size[1]]), board.from([size[0], 0.0]));
    for way in 0..2 {
        // One in five shows better, and is all there is when they are close.
        let (from, to) = (low[way] / step, high[way] / step);
        for line in from.ceil() as i32..=to.floor() as i32 {
            let fifth = line % 5 == 0;
            if !fifth && step * board.times < GAP {
                continue;
            }
            let at = board.to([line as f32 * step; 2])[way];
            let ends = if way == 0 {
                [[at, 0.0], [at, size[1]]]
            } else {
                [[0.0, at], [size[0], at]]
            };
            let faint = Color {
                a: ink.a * 0.4,
                ..ink
            };
            let color = match line {
                0 => strong,
                _ if fifth => ink,
                _ => faint,
            };
            canvas.stroke(Path::line(ends[0], ends[1]), color, Stroke::solid(1.0));
        }
    }
}

pub fn draw(world: &World, canvas: &mut Canvas, size: [f32; 2], shown: &Shown) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let color = |token| theme.color(token);
    let board = Board::new(shown.sight, size);
    let sketch = &shown.sketch;
    grid(
        canvas,
        board,
        size,
        color(Token::SubtleStroke),
        color(Token::StrongStroke),
    );
    let mut guide = Path::builder();
    for line in &shown.guide {
        for (index, at) in line.iter().enumerate() {
            if index == 0 {
                guide.move_to(board.to(*at));
            } else {
                guide.line_to(board.to(*at));
            }
        }
    }
    canvas.stroke(guide.build(), color(Token::Secondary), Stroke::solid(1.5));
    let focus = color(Token::Focus);
    let ink = if shown.is_wrong {
        color(Token::HueRed)
    } else {
        focus
    };
    let spun = sketch.make == Make::Spun;
    let bent = sketch.lines();
    let path = |side: f32| {
        let mut path = Path::builder();
        for line in &bent {
            for (index, at) in line.iter().enumerate() {
                let at = board.to([at[0] * side, at[1]]);
                if index == 0 {
                    path.move_to(at);
                } else {
                    path.line_to(at);
                }
            }
            path.close();
        }
        path.build()
    };
    let faded = |a: f32| Color { a, ..ink };
    // A new outline takes the place of this one.
    let fades = if shown.line.is_empty() { 1.0 } else { 0.3 };
    if spun {
        canvas.fill(path(-1.0), faded(0.1 * fades), FillRule::EvenOdd);
        canvas.stroke(path(-1.0), faded(0.3 * fades), Stroke::solid(1.0));
        let middle = board.to([0.0; 2])[0];
        let axis = Path::line([middle, 0.0], [middle, size[1]]);
        let pen = Stroke::solid(2.0).dashed([6.0, 6.0]);
        canvas.stroke(axis, color(Token::Secondary), pen);
    }
    canvas.fill(path(1.0), faded(0.22 * fades), FillRule::EvenOdd);
    canvas.stroke(path(1.0), faded(fades), Stroke::solid(2.0));

    let line_pen = || Stroke::solid(2.0).with_cap(Cap::Round);
    let back = color(Token::Canvas);
    let dot = |canvas: &mut Canvas, at: [f32; 2], radius: f32, full: bool| {
        let dot = circle(board.to(at), radius);
        canvas.fill(
            dot.clone(),
            if full { ink } else { back },
            FillRule::NonZero,
        );
        canvas.stroke(dot, ink, Stroke::solid(2.0));
    };
    if shown.changes {
        let under = shown.over.filter(|_| !shown.held);
        let under = under.and_then(|at| board.under(sketch, at));
        for (index, corners) in lines(sketch).into_iter().enumerate() {
            for (at, corner) in corners.iter().enumerate() {
                let own = shown
                    .picked
                    .is_some_and(|(line, one)| line == index && one.is_none_or(|one| one == at));
                if own && corner.round > 0.0 {
                    // Where a bend comes from.
                    let count = corners.len();
                    for other in [at + count - 1, at + 1] {
                        let ends = [corner.at, corners[other % count].at].map(|at| board.to(at));
                        let pen = Stroke::solid(1.0).dashed([3.0, 4.0]);
                        canvas.stroke(Path::line(ends[0], ends[1]), faded(0.7), pen);
                    }
                }
                let held = under == Some(Under::Corner([index, at]));
                dot(canvas, corner.at, if held { 6.0 } else { 4.5 }, own);
            }
        }
        if let Some(Under::Side(_, on)) = under {
            dot(canvas, on, 4.0, true);
        }
    }
    if let Some(first) = shown.line.first() {
        let mut points: Vec<[f32; 2]> = shown.line.iter().map(|at| board.to(*at)).collect();
        points.extend(shown.over.filter(|_| !shown.held));
        for ends in points.windows(2) {
            canvas.stroke(Path::line(ends[0], ends[1]), focus, line_pen());
        }
        if !shown.held {
            for at in &shown.line {
                dot(canvas, *at, 3.5, true);
            }
            dot(canvas, *first, 6.0, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::stencil::{square, Stencil};
    use super::*;

    fn sketch(outline: Vec<Corner>) -> Sketch {
        Sketch {
            outline,
            holes: Vec::new(),
            make: Make::Standing,
            thick: 1.0,
            soft: 0.0,
        }
    }

    #[test]
    fn the_pointer_finds_corners_then_sides_then_what_is_inside() {
        let mut sketch = sketch(square([0.0, 0.5], 0.5, 0.0));
        sketch.holes.push(square([0.1, 0.6], 0.1, 1.0));
        let board = Board::new(Sight::around(&sketch), [600.0, 500.0]);
        for at in [[0.3, 0.2], [-0.5, 1.0]] {
            let back = board.from(board.to(at));
            assert!(far(at, back) < 1e-5);
        }
        let under = |at: [f32; 2]| board.under(&sketch, board.to(at));
        assert_eq!(under([0.51, 0.99]), Some(Under::Corner([0, 2])));
        let Some(Under::Side([0, 1], on)) = under([0.51, 0.5]) else {
            panic!("{:?}", under([0.51, 0.5]));
        };
        assert!(far(on, [0.5, 0.5]) < 1e-5);
        assert_eq!(under([-0.3, 0.5]), Some(Under::Inside(0)));
        assert_eq!(under([0.1, 0.6]), Some(Under::Inside(1)));
        // On the bend of a round hole is its corner.
        let bend = [0.1 + 0.0707, 0.6 + 0.0707];
        assert_eq!(under(bend), Some(Under::Corner([1, 2])));
        assert_eq!(under([0.8, 0.5]), None);
    }

    #[test]
    fn a_circle_drawn_by_hand_is_a_few_round_corners() {
        let round = |count: usize, whole: f32| -> Vec<[f32; 2]> {
            let turn = |at: usize| at as f32 / count as f32 * std::f32::consts::TAU * whole;
            let shaky = |at: usize| 0.5 + (at % 3) as f32 * 0.002;
            let on = |at| [turn(at).cos() * shaky(at), turn(at).sin() * shaky(at)];
            (0..=count).map(on).collect()
        };
        let corners = closed(&round(100, 0.99), true, false, 1.0);
        assert!((6..=24).contains(&corners.len()), "{}", corners.len());
        assert!(corners.iter().filter(|c| c.round == 1.0).count() >= corners.len() - 1);
        assert!(rndr_motion::Form::new(sketch(corners)).is_ok());
    }

    #[test]
    fn a_side_drawn_from_top_to_bottom_is_closed_along_the_middle() {
        let side: Vec<[f32; 2]> = (0..=60)
            .map(|at| {
                let down = at as f32 / 60.0;
                [0.4 + (down * 6.0).sin() * 0.1, 1.0 - down]
            })
            .collect();
        let corners = closed(&side, true, true, 1.0);
        let on_middle = corners.iter().filter(|c| c.at[0] == 0.0);
        assert_eq!(on_middle.count(), 2);
        let mut sketch = sketch(corners);
        sketch.make = Make::Spun;
        let form = rndr_motion::Form::new(sketch).unwrap();
        assert!((form.size().y - 1.0).abs() < 0.01 && form.size().x > 0.9);
        // The corners that were clicked stay.
        let clicked = [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]];
        let corners = closed(&clicked, false, false, 1.0);
        assert_eq!(corners, clicked.map(Corner::sharp));
    }

    #[test]
    fn what_it_starts_with_fits_on_the_board() {
        for make in [Make::Standing, Make::Spun] {
            for stencil in Stencil::fitting(make) {
                let mut sketch = sketch(stencil.outline());
                sketch.make = make;
                assert!(Sight::around(&sketch).holds(&sketch), "{stencil:?}");
            }
        }
    }
}
