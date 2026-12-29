//! Paints all of a HUD over the picture of a game.

use std::any::Any;

use rndr_core::{Color, GradientStop, World};
use rndr_motion::glam::Vec3;
use rndr_motion::{OrbitCamera, View};
use rndr_paint::{Affine, Canvas, FillRule, Path, PathGradient};

use super::live::{Live, Living, Moved, FLIES};
use super::look::HudLook;
use super::parts::{Count, Part};
#[cfg(feature = "editor")]
use super::parts::{Given, HudPart};
use super::pen::{clear, mix, At, Font, Pen, Words};
use super::shooter::{paint_danger, paint_struck};
use super::sign::Sign;
use super::story::paint_cinema;
use super::{HudSpot, Mark};
use crate::style::hud::SHADE;

/// The window everything has its size for, in points. In a larger one it is larger.
const USUAL: [f32; 2] = [1280.0, 800.0];
/// How far things are from the edges of the screen, and from each other.
pub(crate) const EDGE: f32 = 24.0;
const GAP: f32 = 12.0;
/// How wide small parts beside each other get, before they go on below.
const ROW: f32 = 460.0;
/// How long what is new takes to come in, in seconds.
const COMES: f32 = 0.32;
const LINE: f32 = 22.0;

/// Large words in the middle.
#[derive(Clone, Debug)]
pub(super) struct Banner {
    pub words: String,
    /// For how many more seconds, and how many it was there for.
    pub left: f32,
    pub age: f32,
}

/// All that is painted over a picture.
#[derive(Clone, Default)]
pub(crate) struct Painting {
    pub camera: OrbitCamera,
    pub(super) look: HudLook,
    pub(super) live: Live,
    /// Which player someone is, over their head.
    pub(super) names: Vec<(Vec3, usize)>,
    /// How much is left of those who have no bar elsewhere.
    pub(super) bars: Vec<(Vec3, [f32; 2])>,
    pub(super) note: Option<Banner>,
    pub(super) banner: Option<Banner>,
    /// How it ended, below that how long it took, and for how long it says so.
    pub(super) end: Option<(&'static str, String, f32)>,
    /// There is a question over it.
    pub(super) asks: bool,
    /// How to play, along the bottom.
    pub hints: Vec<String>,
}

/// Fast at first, and then slower.
pub(super) fn ease(along: f32) -> f32 {
    1.0 - (1.0 - along.clamp(0.0, 1.0)).powi(3)
}

/// How much larger than usual everything is in a window of this size.
pub(super) fn scale([wide, high]: [f32; 2]) -> f32 {
    (wide / USUAL[0]).min(high / USUAL[1]).clamp(0.55, 3.0)
}

/// Where a part goes, and its size without its scale.
pub(super) struct Placed<'a> {
    pub part: &'a Living,
    pub at: [f32; 2],
    size: [f32; 2],
}

impl Placed<'_> {
    /// How large it is on screen.
    pub fn shown(&self) -> [f32; 2] {
        self.size.map(|side| side * self.part.scale)
    }
}

/// Where things of these sizes go in a `spot` of a window of size `all`, one below the other.
/// Small ones go beside each other. Returns how high they are together, too.
pub(crate) fn arrange(
    sizes: &[(bool, [f32; 2])],
    spot: HudSpot,
    all: [f32; 2],
) -> (Vec<[f32; 2]>, f32) {
    /// How many there are beside each other, and the size of all of them.
    struct Row {
        count: usize,
        size: [f32; 2],
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut goes_on = false;
    for (is_small, size) in sizes {
        match rows.last_mut() {
            Some(row) if goes_on && *is_small && row.size[0] + size[0] <= ROW => {
                row.size[0] += GAP / 2.0 + size[0];
                row.size[1] = row.size[1].max(size[1]);
                row.count += 1;
            }
            _ => rows.push(Row {
                count: 1,
                size: *size,
            }),
        }
        goes_on = *is_small;
    }
    let gaps = GAP * rows.len().saturating_sub(1) as f32;
    let tall = rows.iter().map(|row| row.size[1]).sum::<f32>() + gaps;
    let mut y = corner(spot, [0.0, tall], all)[1];
    let mut places = Vec::with_capacity(sizes.len());
    for row in rows {
        let from = places.len();
        let mut x = corner(spot, row.size, all)[0];
        for (_, [wide, _]) in &sizes[from..from + row.count] {
            let is_right = spot.cell()[0] == 2;
            // The first one is at the edge there too.
            let left = if is_right {
                2.0 * corner(spot, row.size, all)[0] + row.size[0] - x - wide
            } else {
                x
            };
            places.push([left, y]);
            x += wide + GAP / 2.0;
        }
        y += row.size[1] + GAP;
    }
    (places, tall)
}

/// Where the top left of something alone in a `spot` is.
pub(crate) fn corner(spot: HudSpot, size: [f32; 2], all: [f32; 2]) -> [f32; 2] {
    let cell = spot.cell();
    std::array::from_fn(|way| match cell[way] {
        0 => EDGE,
        1 => (all[way] - size[way]) / 2.0,
        _ => all[way] - EDGE - size[way],
    })
}

/// Put the parts that are in line in a `spot` where they go in a window of size `all`. Returns
/// how high they are together, too.
fn place<'a>(
    parts: &'a [Living],
    spot: HudSpot,
    pen: &Pen,
    all: [f32; 2],
) -> (Vec<Placed<'a>>, f32) {
    let there = parts
        .iter()
        .filter(|part| part.spot == spot && part.off.is_none());
    let there = there.map(|part| (part, part.part.size(pen)));
    let there: Vec<_> = there.filter(|(_, size)| size[1] > 0.0).collect();
    let sizes = there
        .iter()
        .map(|(part, size)| (part.part.is_small(), size.map(|side| side * part.scale)));
    let (places, tall) = arrange(&sizes.collect::<Vec<_>>(), spot, all);
    let placed = there.into_iter().zip(places);
    let placed = placed.map(|((part, size), at)| Placed { part, at, size });
    (placed.collect(), tall)
}

/// The parts that aren't in line, where they are.
fn place_free<'a>(parts: &'a [Living], pen: &Pen, all: [f32; 2]) -> Vec<Placed<'a>> {
    let free = parts.iter().filter_map(|part| {
        let off = part.off?;
        let size = part.part.size(pen);
        let from = corner(part.spot, size.map(|side| side * part.scale), all);
        let at = [from[0] + off[0], from[1] + off[1]];
        (size[1] > 0.0).then_some(Placed { part, at, size })
    });
    free.collect()
}

/// Where a part of a design is.
#[cfg(feature = "editor")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HudBox {
    pub id: u32,
    pub at: [f32; 2],
    pub size: [f32; 2],
    /// It goes beside others.
    pub is_small: bool,
}

/// Paint `part` by itself, as large as fits.
#[cfg(feature = "editor")]
pub(crate) fn paint_alone(
    part: &HudPart,
    look: &HudLook,
    world: &World,
    canvas: &mut Canvas,
    size: [f32; 2],
) {
    let Given::Painted(part) = &part.given else {
        return;
    };
    let mut pen = Pen {
        world,
        canvas,
        look,
        size,
        flip: false,
    };
    let own = part.size(&pen);
    let fits = (size[0] / own[0].max(1.0)).min(size[1] / own[1].max(1.0));
    let scale = fits.min(1.0);
    let at: [f32; 2] = std::array::from_fn(|way| (size[way] - own[way] * scale) / 2.0);
    let to = Affine::scale(scale).then(Affine::translate(at[0], at[1]));
    pen.canvas.push_transform(to);
    let moved = Moved::at_rest(&part.values());
    pen.within([0.0; 2], own, false, |pen| part.paint(pen, &moved));
    pen.canvas.pop_transform();
}

/// Paint a sign in the middle, `large` points large.
#[cfg(feature = "editor")]
pub(crate) fn paint_sign(
    sign: Sign,
    look: &HudLook,
    world: &World,
    canvas: &mut Canvas,
    size: [f32; 2],
    large: f32,
) {
    let mut pen = Pen {
        world,
        canvas,
        look,
        size,
        flip: false,
    };
    pen.sign(sign, size[0] / 2.0, size[1] / 2.0, large, look.ink);
}

impl Painting {
    /// How much room its parts take in a `spot` of a window, from the edge.
    pub(super) fn room(&self, world: &World, spot: HudSpot, size: [f32; 2]) -> f32 {
        let scale = scale(size);
        let mut nothing = Canvas::new();
        let all = size.map(|side| side / scale);
        let pen = self.pen(world, &mut nothing, all);
        let (placed, tall) = place(&self.live.parts, spot, &pen, all);
        if placed.is_empty() {
            0.0
        } else {
            (tall + GAP) * scale
        }
    }

    fn pen<'a>(&'a self, world: &'a World, canvas: &'a mut Canvas, size: [f32; 2]) -> Pen<'a> {
        Pen {
            world,
            canvas,
            look: &self.look,
            size,
            flip: false,
        }
    }

    /// Without what is over places in the scene, for where there is none.
    #[cfg(feature = "editor")]
    pub(crate) fn alone(mut self) -> Self {
        (self.names, self.bars) = (Vec::new(), Vec::new());
        self.live.marks.clear();
        self
    }

    /// Where the parts of a design are in a window of the usual size, those last that are
    /// over the others.
    #[cfg(feature = "editor")]
    pub(crate) fn boxes(&self, world: &World, canvas: &mut Canvas, size: [f32; 2]) -> Vec<HudBox> {
        let pen = self.pen(world, canvas, size);
        let mut placed = self.placed(&pen, size);
        placed.sort_by_key(|placed| !placed.part.behind);
        let boxes = placed.into_iter().filter_map(|placed| {
            Some(HudBox {
                id: placed.part.id.filter(|_| !placed.part.leaves)?,
                at: placed.at,
                size: placed.shown(),
                is_small: placed.part.part.is_small(),
            })
        });
        boxes.collect()
    }

    pub fn paint(&self, world: &World, canvas: &mut Canvas, size: [f32; 2]) {
        let scale = scale(size);
        let all = size.map(|side| side / scale);
        canvas.push_transform(Affine::scale(scale));
        let mut pen = self.pen(world, canvas, all);
        let view = View {
            camera: self.camera,
            size: all,
        };
        if let Some((color, much)) = self.live.edge {
            edges(&mut pen, color, much * (1.0 - self.live.away));
        }
        self.paint_over(&mut pen, view);
        if self.live.away < 1.0 {
            self.paint_aim(&mut pen);
        }
        let hints = self.hints.len() as f32 * LINE;
        if self.live.away < 1.0 {
            let placed = self.placed(&pen, all);
            let (under, over): (Vec<_>, Vec<_>) =
                placed.into_iter().partition(|placed| placed.part.behind);
            for placed in under.into_iter().chain(over) {
                self.paint_part(&mut pen, placed, hints);
            }
        }
        self.paint_hints(&mut pen, hints);
        if let Some(note) = &self.note {
            self.paint_note(&mut pen, note);
        }
        if let Some(banner) = &self.banner {
            paint_banner(&mut pen, banner);
        }
        paint_cinema(&mut pen, self.live.cinema);
        if let Some(titled) = &self.live.titled {
            titled.title.paint(&mut pen, titled.age, ease(titled.shown));
        }
        if self.asks {
            shade(&mut pen, 0.5);
        }
        if let Some((words, time, age)) = &self.end {
            paint_end(&mut pen, words, *age);
            self.paint_counts(&mut pen, time, *age);
        }
        canvas.pop_transform();
    }

    /// What there is to aim with, and what goes on around that.
    fn paint_aim(&self, pen: &mut Pen) {
        let aim = &self.live.aim;
        if let Some(given) = &aim.given {
            given.paint(pen, aim.spread);
            if let Some((age, is_last)) = aim.struck {
                paint_struck(pen, age, is_last);
            }
        }
        for (from, age) in &self.live.dangers {
            let seen = self.camera.view().transform_point3(*from);
            let turn = seen.x.atan2(-seen.z) / std::f32::consts::TAU;
            paint_danger(pen, turn, Live::warns(*age));
        }
    }

    /// All parts where they go, those last that are over the others.
    pub(super) fn placed(&self, pen: &Pen, all: [f32; 2]) -> Vec<Placed<'_>> {
        // What is in the middle is over the rest.
        let sides = HudSpot::ALL.into_iter().filter(|s| *s != HudSpot::Middle);
        let spots = sides.chain([HudSpot::Middle]);
        let in_line = spots.flat_map(|spot| place(&self.live.parts, spot, pen, all).0);
        let free = place_free(&self.live.parts, pen, all);
        in_line.chain(free).collect()
    }

    fn paint_part(&self, pen: &mut Pen, placed: Placed, hints: f32) {
        let shown = placed.shown();
        let Placed { part, at, size } = placed;
        let [across, down] = part.spot.cell();
        let up = if down == 2 { hints } else { 0.0 };
        let there = ease(1.0 - self.live.away) * ease(1.0 - part.gone);
        let come = ease(part.moved.age / COMES) * there;
        let out = 1.0 - come;
        // Out over the edge it is nearest to.
        let [wide, high] = pen.size;
        let from = match (across, down) {
            (0, _) => [-(shown[0] + at[0]) * out, 0.0],
            (2, _) => [(wide - at[0]) * out, 0.0],
            (_, 0) => [0.0, -(shown[1] + at[1]) * out],
            (_, 2) => [0.0, (high - at[1] + up) * out],
            _ => [0.0; 2],
        };
        let sway = self.live.sway * self.look.sways;
        let at = [at[0] + from[0] + sway.x, at[1] + from[1] - up + sway.y];
        let to = Affine::scale(part.scale).then(Affine::translate(at[0], at[1]));
        pen.canvas.push_transform(to);
        pen.within([0.0; 2], size, across == 2, |pen| {
            if [across, down] == [1, 1] {
                let middle = size.map(|side| side / 2.0);
                let grown = (ease(part.moved.age / 0.18) * there).max(0.01);
                pen.scaled(middle, grown, |pen| part.part.paint(pen, &part.moved));
            } else {
                part.part.paint(pen, &part.moved);
            }
        });
        pen.canvas.pop_transform();
    }

    /// What is over places in the scene.
    fn paint_over(&self, pen: &mut Pen, view: View) {
        let look = pen.look;
        for (at, [now, before]) in &self.bars {
            let Some([x, y]) = view.project(*at) else {
                continue;
            };
            pen.within([x - 34.0, y - 9.0], [70.0, 10.0], false, |pen| {
                pen.bar([0.0, 0.0, 66.0, 9.0], *now, *before, look.foe);
            });
        }
        for (at, player) in &self.names {
            let Some([x, y]) = view.project(*at) else {
                continue;
            };
            let color = look.player(*player);
            let name = format!("P{}", player + 1);
            let words = Words {
                text: &name,
                size: 20.0,
                color,
                font: Font::Large,
                at: At::Middle,
            };
            let y = y + (self.live.time * 3.0).sin() * 2.0;
            pen.write(words, x, y - 20.0);
            let arrow = [[x - 7.0, y - 10.0], [x + 7.0, y - 10.0], [x, y - 1.0]];
            pen.fill(Path::polygon(&arrow), color);
        }
        for (at, mark) in self.live.marks.iter().filter(|_| self.live.away <= 0.0) {
            paint_mark(pen, view, *at, mark, self.live.time);
        }
        for flying in &self.live.flying {
            let Some([x, y]) = view.project(flying.from) else {
                continue;
            };
            let along = flying.age / FLIES;
            let up = ease(along * 1.4) * 64.0;
            // Large when it starts, and small when it is gone.
            let size = if flying.is_last { 46.0 } else { 32.0 };
            let grown = 1.0 + 0.9 * (1.0 - (flying.age / 0.14)).max(0.0);
            let gone = ((along - 0.65) / 0.35).max(0.0);
            let color = if flying.is_hero {
                look.low[0]
            } else if flying.is_last {
                look.gold
            } else {
                look.ink
            };
            // Which player it is stays readable.
            let beside: f32 = if flying.is_hero { 48.0 } else { 0.0 };
            let aside = beside.copysign(flying.side) + flying.side * 46.0 * ease(along);
            let at = [x + aside, y - up];
            pen.scaled(at, grown * (1.0 - gone * 0.5), |pen| {
                let words = Words {
                    text: &flying.words,
                    size,
                    color: clear(color, 1.0 - gone),
                    font: Font::Large,
                    at: At::Middle,
                };
                pen.write(words, at[0], at[1]);
            });
        }
    }

    /// How much there was of everything at the end, and how long it took.
    fn paint_counts(&self, pen: &mut Pen, time: &str, age: f32) {
        let given = self.live.parts.iter().filter_map(|part| {
            let part: &dyn Any = &*part.part;
            part.downcast_ref::<Count>().cloned()
        });
        let mut counts: Vec<Count> = given.collect();
        if !counts.iter().any(|count| count.is_named("Time")) {
            counts.push(Count::named("Time", time).sign(Sign::Clock));
        }
        let sizes: Vec<[f32; 2]> = counts.iter().map(|count| count.size(pen)).collect();
        let gaps = GAP * (sizes.len() - 1) as f32;
        let all = sizes.iter().map(|[wide, _]| wide).sum::<f32>() + gaps;
        let mut x = (pen.size[0] - all) / 2.0;
        for (n, (count, size)) in counts.iter().zip(sizes).enumerate() {
            // One after the other.
            let come = ease((age - 0.35 - n as f32 * 0.12) / 0.3);
            let y = pen.size[1] * 0.34 + 106.0;
            if come > 0.0 {
                pen.within([x, y], size, false, |pen| {
                    let middle = size.map(|side| side / 2.0);
                    pen.scaled(middle, come, |pen| count.paint(pen, &Moved::still(age)));
                });
            }
            x += size[0] + GAP;
        }
    }

    fn paint_hints(&self, pen: &mut Pen, tall: f32) {
        if self.hints.is_empty() {
            return;
        }
        let [wide, high] = pen.size;
        let band = Path::round_rect(pen.rect(0.0, high - tall - 46.0, wide, tall + 46.0), 0.0);
        pen.fade(
            band,
            [clear(SHADE, 0.0), clear(SHADE, 0.72)],
            high - tall - 46.0,
            tall + 30.0,
        );
        for (n, hint) in self.hints.iter().enumerate() {
            let words = Words {
                text: hint,
                size: 15.0,
                color: pen.look.ink,
                font: Font::Small,
                at: At::Middle,
            };
            let y = high - tall - 2.0 + LINE * n as f32;
            pen.write(words, wide / 2.0, y);
        }
    }

    fn paint_note(&self, pen: &mut Pen, note: &Banner) {
        let words = Words {
            text: &note.words,
            size: 24.0,
            color: pen.look.ink,
            font: Font::Large,
            at: At::Middle,
        };
        let come = ease(note.age / 0.2) * ease(note.left / 0.2);
        let wide = (pen.wide(&words) + 56.0) * come;
        let (_, tall) = place(&self.live.parts, HudSpot::Top, pen, pen.size);
        let at = [(pen.size[0] - wide) / 2.0, EDGE + tall + GAP + 6.0];
        pen.within(at, [wide, 42.0], false, |pen| {
            pen.back(0.0, 0.0, wide - 9.0, 42.0);
            let edge = pen.slab(0.0, 0.0, wide - 9.0, 42.0);
            pen.glow(&edge, pen.look.gold, 0.5);
            pen.line(edge, pen.look.gold, 1.5);
            if come > 0.9 {
                pen.write(words, wide / 2.0, 21.0);
            }
        });
    }
}

/// A colour that comes in from all sides of the screen.
fn edges(pen: &mut Pen, color: Color, much: f32) {
    if much <= 0.0 {
        return;
    }
    let [wide, high] = pen.size;
    let far = high * 0.26;
    let sides = [
        ([0.0, 0.0, wide, far], [[0.0, 0.0], [0.0, far]]),
        (
            [0.0, high - far, wide, far],
            [[0.0, high], [0.0, high - far]],
        ),
        ([0.0, 0.0, far, high], [[0.0, 0.0], [far, 0.0]]),
        (
            [wide - far, 0.0, far, high],
            [[wide, 0.0], [wide - far, 0.0]],
        ),
    ];
    for ([x, y, w, h], [from, to]) in sides {
        let stops = [(0.0, 0.62), (0.4, 0.2), (1.0, 0.0)];
        let stops = stops.map(|(at, a)| GradientStop::new(at, clear(color, a * much)));
        let gradient = PathGradient::linear(from, to, stops.to_vec());
        let path = Path::round_rect(pen.rect(x, y, w, h), 0.0);
        pen.canvas.fill_gradient(path, gradient, FillRule::NonZero);
    }
}

/// Something to go to, or an arrow that says where it is.
fn paint_mark(pen: &mut Pen, view: View, place: Vec3, mark: &Mark, time: f32) {
    let look = pen.look;
    let color = mark.color.unwrap_or(look.gold);
    let [wide, high] = pen.size;
    // What is nearer to an edge is as good as out of the picture.
    const IN: f32 = 44.0;
    let shown = view
        .project(place)
        .filter(|[x, y]| (IN..=wide - IN).contains(x) && (IN..=high - IN).contains(y));
    let (at, way) = match shown {
        Some(at) => (at, None),
        None if mark.is_near => return,
        None => {
            // Seen from the camera. What is behind it is down, as one turns around for it.
            let seen = view.camera.view().transform_point3(place);
            let way = [seen.x, seen.z.max(0.0) - seen.y];
            let long = way[0].hypot(way[1]).max(1e-3);
            let way = way.map(|v| v / long);
            // On a ring, which is clear of what is along the edges.
            let at = [wide * (0.5 + 0.32 * way[0]), high * (0.5 + 0.29 * way[1])];
            (at, Some(way))
        }
    };
    let bob = if way.is_none() {
        (time * 2.6).sin() * 3.0 - 20.0
    } else {
        0.0
    };
    let [x, y] = [at[0], at[1] + bob];
    let round = Path::ellipse([x, y], [18.0; 2]);
    pen.glow(&round, color, 0.7);
    pen.fill(round.clone(), look.back.with_alpha(0.88));
    pen.line(round, color, 2.5);
    pen.sign(mark.sign, x, y, 20.0, color);
    let arrow = |[wx, wy]: [f32; 2]| {
        let on = |far: f32, side: f32| [x + wx * far - wy * side, y + wy * far + wx * side];
        Path::polygon(&[on(34.0, 0.0), on(23.0, -8.0), on(23.0, 8.0)])
    };
    pen.fill(arrow(way.unwrap_or([0.0, 1.0])), color);
    if mark.is_near && mark.words.is_empty() {
        return;
    }
    let far = place.distance(view.camera.target);
    let told = match (mark.is_near, mark.words.is_empty()) {
        (true, _) => mark.words.clone(),
        (false, true) => format!("{far:.0} m"),
        (false, false) => format!("{}  {far:.0} m", mark.words),
    };
    let words = Words {
        text: &told,
        size: 17.0,
        color: look.ink,
        font: Font::Small,
        at: At::Middle,
    };
    let half = pen.wide(&words) / 2.0 + 12.0;
    let below = if y > high - 120.0 { -32.0 } else { 0.0 };
    let y = if way.is_none() {
        y - 32.0
    } else {
        y + 46.0 + below * 2.9
    };
    pen.write(words, x.clamp(half, wide - half), y);
}

/// A dark band over all of the width, which is thinnest at its ends.
fn band(pen: &mut Pen, middle: f32, tall: f32, strong: f32) {
    let look = pen.look;
    let wide = pen.size[0];
    let across = |pen: &mut Pen, y: f32, h: f32, color: Color, a: [f32; 3]| {
        let stops = [
            (0.0, a[0]),
            (0.25, a[1]),
            (0.5, a[2]),
            (0.75, a[1]),
            (1.0, a[0]),
        ];
        let stops = stops.map(|(at, a)| GradientStop::new(at, clear(color, a)));
        let gradient = PathGradient::linear([0.0, 0.0], [wide, 0.0], stops.to_vec());
        let path = Path::round_rect(pen.rect(0.0, y, wide, h), 0.0);
        pen.canvas.fill_gradient(path, gradient, FillRule::NonZero);
    };
    let top = middle - tall / 2.0;
    let back = look.back.with_alpha(1.0);
    across(pen, top, tall, back, [0.0, 0.70 * strong, 0.86 * strong]);
    for y in [top - 1.5, top + tall - 1.5] {
        across(pen, y, 3.0, look.gold, [0.0, 0.35 * strong, strong]);
    }
}

fn paint_banner(pen: &mut Pen, banner: &Banner) {
    let look = pen.look;
    let [wide, high] = pen.size;
    let (come, goes) = (ease(banner.age / 0.24), ease(banner.left / 0.22));
    let (first, second) = match banner.words.split_once('\n') {
        Some((first, second)) => (first, second),
        None => (banner.words.as_str(), ""),
    };
    let has_second = !second.is_empty();
    let middle = high * 0.31;
    let tall = if has_second { 164.0 } else { 124.0 } * come * goes;
    band(pen, middle, tall, come * goes);
    let mut size = 92.0;
    let words = |text, size, color| Words {
        text,
        size,
        color,
        font: Font::Large,
        at: At::Middle,
    };
    let long = pen.wide(&words(first, size, look.ink));
    size *= (wide * 0.86 / long.max(1.0)).min(1.0);
    // It rushes in from one side, slows down, and leaves by the other.
    let slow = (banner.age * 10.0).min(24.0);
    let x = wide / 2.0 - (1.0 - come) * wide * 0.5 + slow - 12.0 + (1.0 - goes) * wide * 0.4;
    let ink = clear(look.ink, come * goes);
    let y = middle - if has_second { 20.0 } else { 0.0 };
    pen.write(words(first, size, ink), x, y);
    if has_second {
        let x = wide - x;
        pen.write(
            words(second, 30.0, clear(look.gold, come * goes)),
            x,
            middle + 48.0,
        );
    }
}

/// Make all of the picture darker.
fn shade(pen: &mut Pen, much: f32) {
    let [wide, high] = pen.size;
    let all = Path::round_rect(pen.rect(0.0, 0.0, wide, high), 0.0);
    pen.fill(all, clear(SHADE, much));
}

fn paint_end(pen: &mut Pen, told: &str, age: f32) {
    let look = pen.look;
    let [wide, high] = pen.size;
    let come = ease(age / 0.5);
    shade(pen, 0.62 * come);
    let middle = high * 0.34;
    band(pen, middle, 170.0 * come, come);
    let is_won = told == super::WON;
    let color = if is_won { look.gold } else { look.low[0] };
    let grown = 1.0 + 0.6 * (1.0 - ease(age / 0.35));
    pen.scaled([wide / 2.0, middle], grown, |pen| {
        let words = Words {
            text: told,
            size: 124.0,
            color: clear(mix(color, look.ink, 0.25), come),
            font: Font::Large,
            at: At::Middle,
        };
        pen.write(words, wide / 2.0, middle);
    });
}
