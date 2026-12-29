//! The picture a HUD is made over: where its parts are, and dragging them.

use rndr_core::{Color, Rect, World};
use rndr_kit::{PointerButton, PointerEvent, PointerKind};
use rndr_paint::{Affine, Canvas, FillRule, Path, Stroke};
use rndr_ui::{Token, UiTheme};

use super::HudMaker;
use crate::editor::CLICK;
use crate::hud::{arrange, corner, HudBox, HudSpot, Painting, EDGE};

/// The shapes a screen can have: what people call it, and its width over its height.
pub(super) const SCREENS: [(&str, f32); 4] = [
    ("16:10", 1.6),
    ("16:9", 16.0 / 9.0),
    ("4:3", 4.0 / 3.0),
    ("21:9", 21.0 / 9.0),
];
/// How high a screen is, in the points that a HUD is made in.
const HIGH: f32 = 800.0;
/// The room around the picture.
const ROOM: f32 = 18.0;
/// From how near something goes to a line, and into line with others, on screen.
const SNAPS: f32 = 6.0;
const JOINS: f32 = 22.0;
/// How near the pointer has to be to the handle.
const HANDLE: f32 = 12.0;

/// How large a screen is.
pub(super) fn screen(at: usize) -> [f32; 2] {
    [(HIGH * SCREENS[at].1).round(), HIGH]
}

/// Where everything was painted.
#[derive(Clone, Debug, Default)]
pub(super) struct Stage {
    pub boxes: Vec<HudBox>,
    /// How large all of it is on screen, with the room around the picture.
    size: [f32; 2],
    /// How large the picture is there.
    scale: f32,
}

impl Stage {
    /// How many times as high all of it is as the picture.
    pub fn more(&self) -> f32 {
        if self.scale > 0.0 {
            self.size[1] / (HIGH * self.scale)
        } else {
            // About what it is in a new window, until it was painted.
            1.5
        }
    }
}

/// Where the picture is in `size`: how large, and its top left.
fn fit(size: [f32; 2], screen: [f32; 2]) -> (f32, [f32; 2]) {
    let room = size.map(|side| (side - 2.0 * ROOM).max(1.0));
    let scale = (room[0] / screen[0]).min(room[1] / screen[1]);
    let at = std::array::from_fn(|way| (size[way] - screen[way] * scale) / 2.0);
    (scale, at)
}

/// What the pointer holds.
#[derive(Clone, Debug)]
pub(super) enum Hold {
    Part {
        from: [f32; 2],
        /// The part as it was then.
        was: HudBox,
        moved: bool,
    },
    Handle {
        /// What stays where it is.
        anchor: [f32; 2],
        from: [f32; 2],
        scale: f32,
    },
}

/// A line that something went to: across or down, and where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Guide {
    pub is_across: bool,
    pub at: f32,
}

fn handle(canvas: &mut Canvas, at: [f32; 2], radius: f32, fill: Color, edge: Color) {
    let dot = Path::ellipse(at, [radius; 2]);
    canvas.fill(dot.clone(), fill, FillRule::NonZero);
    canvas.stroke(dot, edge, Stroke::solid(2.0));
}

/// The corner a part is made larger at, and the one across from that.
fn handle_of(one: &HudBox, spot: HudSpot) -> ([f32; 2], [f32; 2]) {
    let cell = spot.cell();
    let far = std::array::from_fn(|way| match cell[way] {
        2 => one.at[way],
        _ => one.at[way] + one.size[way],
    });
    let anchor =
        std::array::from_fn(|way| one.at[way] + one.size[way] * f32::from(cell[way]) / 2.0);
    (far, anchor)
}

fn far(one: [f32; 2], other: [f32; 2]) -> f32 {
    (one[0] - other[0]).hypot(one[1] - other[1])
}

impl HudMaker {
    /// The pointer over the picture. `free` is when nothing goes to lines.
    pub(super) fn point(&mut self, event: PointerEvent, free: bool) {
        let screen = screen(self.screen);
        let (scale, at) = fit(event.size, screen);
        let here: [f32; 2] = std::array::from_fn(|way| (event.at[way] - at[way]) / scale);
        match event.kind {
            PointerKind::Hover => self.over = Some(here),
            PointerKind::Press if event.button == PointerButton::Left => {
                self.commit();
                self.over = Some(here);
                self.take(here, scale);
            }
            PointerKind::Drag => {
                self.over = Some(here);
                self.drag(here, scale, free);
            }
            PointerKind::Release => {
                self.hold = None;
                self.guides.clear();
                self.commit();
            }
            PointerKind::Press | PointerKind::Scroll(_) => {}
        }
    }

    fn box_of(&self, id: u32) -> Option<HudBox> {
        let seen = self.seen.borrow();
        seen.boxes.iter().find(|one| one.id == id).copied()
    }

    /// What is under the pointer: the one on top, but the one that is picked before all
    /// others.
    fn under(&self, at: [f32; 2]) -> Option<HudBox> {
        let inside = |one: &&HudBox| {
            (0..2).all(|way| (one.at[way]..=one.at[way] + one.size[way]).contains(&at[way]))
        };
        let seen = self.seen.borrow();
        let picked = seen.boxes.iter().find(|one| Some(one.id) == self.picked);
        let mut all = picked.into_iter().chain(seen.boxes.iter().rev());
        all.find(inside).copied()
    }

    fn take(&mut self, here: [f32; 2], scale: f32) {
        if let Some((piece, one)) = self
            .piece()
            .and_then(|piece| Some((piece, self.box_of(piece.id)?)))
        {
            let (handle, anchor) = handle_of(&one, piece.spot);
            if far(handle, here) * scale < HANDLE {
                let scale = piece.scale;
                self.begin("larger");
                self.hold = Some(Hold::Handle {
                    anchor,
                    from: here,
                    scale,
                });
                return;
            }
        }
        let under = self.under(here);
        self.pick(under.map(|one| one.id));
        if let Some(was) = under {
            self.hold = Some(Hold::Part {
                from: here,
                was,
                moved: false,
            });
        }
    }

    fn drag(&mut self, here: [f32; 2], scale: f32, free: bool) {
        match &mut self.hold {
            Some(Hold::Part { from, was, moved }) => {
                let by = [here[0] - from[0], here[1] - from[1]];
                *moved |= by[0].hypot(by[1]) * scale > CLICK;
                if *moved {
                    let to = [was.at[0] + by[0], was.at[1] + by[1]];
                    let was = *was;
                    self.begin("moved");
                    self.move_to(was, to, scale, free);
                }
            }
            Some(Hold::Handle {
                anchor,
                from,
                scale: was,
            }) => {
                let times = far(here, *anchor) / far(*from, *anchor).max(1.0);
                let mut scale = *was * times;
                // The usual size is one to come back to.
                if !free && (scale - 1.0).abs() < 0.04 {
                    scale = 1.0;
                }
                let scale = (scale.clamp(0.3, 4.0) * 100.0).round() / 100.0;
                if let Some(piece) = self.piece_mut() {
                    piece.scale = scale;
                }
            }
            None => {}
        }
    }

    /// Have the part that is held have its top left at `to`, or in line with others when
    /// that is near.
    fn move_to(&mut self, held: HudBox, to: [f32; 2], scale: f32, free: bool) {
        let all = screen(self.screen);
        let middle: [f32; 2] = std::array::from_fn(|way| to[way] + held.size[way] / 2.0);
        // Out of the picture nobody would find it again.
        let inside = |way: usize| middle[way].clamp(0.0, all[way]);
        let cell = [inside(0) / all[0], inside(1) / all[1]].map(|part| (part * 3.0).min(2.0) as u8);
        let spot = HudSpot::ALL[usize::from(cell[1] * 3 + cell[0])];
        let to: [f32; 2] = std::array::from_fn(|way| to[way] + inside(way) - middle[way]);
        self.guides.clear();
        if !free {
            if let Some(before) = self.slot(held, spot, to, scale) {
                return self.put(held.id, spot, None, before);
            }
        }
        let to = if free { to } else { self.snap(held, to, scale) };
        let from = corner(spot, held.size, all);
        let off = std::array::from_fn(|way| (to[way] - from[way]).round());
        self.put(held.id, spot, Some(off), None);
    }

    /// Where it fits in line in `spot` when it is near that: before which part, or after all
    /// of them.
    fn slot(&self, held: HudBox, spot: HudSpot, to: [f32; 2], scale: f32) -> Option<Option<u32>> {
        let all = screen(self.screen);
        let there = self
            .design
            .parts
            .iter()
            .filter(|piece| piece.spot == spot && piece.off.is_none() && piece.id != held.id);
        let there: Vec<HudBox> = there.filter_map(|piece| self.box_of(piece.id)).collect();
        let slots = (0..=there.len()).map(|at| {
            let mut with = there.clone();
            with.insert(at, held);
            let sizes: Vec<_> = with.iter().map(|one| (one.is_small, one.size)).collect();
            let (places, _) = arrange(&sizes, spot, all);
            (far(places[at], to) * scale, there.get(at).map(|one| one.id))
        });
        let near = slots.min_by(|a, b| a.0.total_cmp(&b.0));
        near.filter(|(far, _)| *far < JOINS)
            .map(|(_, before)| before)
    }

    /// Put a part there, and before another one of those in line.
    fn put(&mut self, id: u32, spot: HudSpot, off: Option<[f32; 2]>, before: Option<u32>) {
        let parts = &mut self.design.parts;
        let Some(at) = parts.iter().position(|piece| piece.id == id) else {
            return;
        };
        (parts[at].spot, parts[at].off) = (spot, off);
        if off.is_some() {
            return;
        }
        let piece = parts.remove(at);
        let before = before.and_then(|id| parts.iter().position(|piece| piece.id == id));
        let last = || {
            let mut in_line = parts.iter().rev();
            in_line.position(|piece| piece.spot == spot && piece.off.is_none())
        };
        let to = before.unwrap_or_else(|| last().map_or(at, |back| parts.len() - back));
        parts.insert(to.min(parts.len()), piece);
    }

    /// Have it at a line when it is near one: the edges, the middle, or a side of another
    /// part.
    fn snap(&mut self, held: HudBox, to: [f32; 2], scale: f32) -> [f32; 2] {
        let all = screen(self.screen);
        let seen = self.seen.borrow();
        let others: Vec<HudBox> = seen
            .boxes
            .iter()
            .filter(|one| one.id != held.id)
            .copied()
            .collect();
        drop(seen);
        std::array::from_fn(|way| {
            let sides = |at: f32, size: f32| [at, at + size / 2.0, at + size];
            let edges = [EDGE, all[way] / 2.0, all[way] - EDGE];
            let lines = others.iter().map(|one| sides(one.at[way], one.size[way]));
            let lines = std::iter::once(edges).chain(lines).enumerate();
            let own = sides(to[way], held.size[way]);
            let mut best: Option<(f32, f32)> = None;
            for (n, lines) in lines {
                for (which, line) in lines.into_iter().enumerate() {
                    for (side, own) in own.into_iter().enumerate() {
                        // The middle goes to a middle, and a side to a side.
                        if (which == 1) != (side == 1) || (n == 0 && which != side) {
                            continue;
                        }
                        let by = line - own;
                        let is_near = by.abs() * scale < SNAPS;
                        if is_near && best.is_none_or(|(best, _)| by.abs() < best.abs()) {
                            best = Some((by, line));
                        }
                    }
                }
            }
            match best {
                Some((by, at)) => {
                    let is_across = way == 1;
                    self.guides.push(Guide { is_across, at });
                    to[way] + by
                }
                None => to[way],
            }
        })
    }

    /// Paints it.
    pub(super) fn shown(&self) -> impl Fn(&World, &mut Canvas, [f32; 2]) + 'static {
        let painting: Painting = self.overlay.painting(&self.play);
        let seen = std::rc::Rc::clone(&self.seen);
        let (all, guides) = (screen(self.screen), self.guides.clone());
        let picked = self.piece().map(|piece| (piece.id, piece.spot));
        let in_line = self.piece().is_some_and(|piece| piece.off.is_none());
        let held = self.hold.is_some();
        let over = self.over.filter(|_| !held).and_then(|at| self.under(at));
        move |world, canvas, size| {
            let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
            let (scale, at) = fit(size, all);
            let to = Affine::scale(scale).then(Affine::translate(at[0], at[1]));
            canvas.push_transform(to);
            painting.paint(world, canvas, all);
            canvas.pop_transform();
            let boxes = painting.boxes(world, canvas, all);

            // Around the picture.
            let [wide, high] = size;
            let [right, bottom] = [at[0] + all[0] * scale, at[1] + all[1] * scale];
            let around = theme.color(Token::Canvas);
            for [x, y, w, h] in [
                [0.0, 0.0, wide, at[1]],
                [0.0, bottom, wide, high - bottom],
                [0.0, at[1], at[0], bottom - at[1]],
                [right, at[1], wide - right, bottom - at[1]],
            ] {
                let bar = Path::round_rect(Rect { x, y, w, h }, 0.0);
                canvas.fill(bar, around, FillRule::NonZero);
            }

            let on = |place: [f32; 2]| [at[0] + place[0] * scale, at[1] + place[1] * scale];
            let outline = |one: &HudBox| {
                let [x, y] = on(one.at);
                let [w, h] = one.size.map(|side| side * scale);
                let all = Rect {
                    x: x - 3.0,
                    y: y - 3.0,
                    w: w + 6.0,
                    h: h + 6.0,
                };
                Path::round_rect(all, 4.0)
            };
            let focus = theme.color(Token::Focus);
            if let Some(over) = over.filter(|over| picked.is_none_or(|(id, _)| id != over.id)) {
                canvas.stroke(outline(&over), focus.with_alpha(0.55), Stroke::solid(1.0));
            }
            for guide in &guides {
                let ends = if guide.is_across {
                    [on([0.0, guide.at]), on([all[0], guide.at])]
                } else {
                    [on([guide.at, 0.0]), on([guide.at, all[1]])]
                };
                canvas.stroke(Path::line(ends[0], ends[1]), focus, Stroke::solid(1.0));
            }
            if let Some((id, spot)) = picked {
                if let Some(one) = boxes.iter().find(|one| one.id == id) {
                    canvas.stroke(outline(one), focus, Stroke::solid(2.0));
                    if held && !in_line {
                        // Where it hangs on.
                        let from = corner(spot, [0.0; 2], all);
                        handle(canvas, on(from), 3.0, focus, focus);
                    }
                    let (corner, _) = handle_of(one, spot);
                    let edge = theme.color(Token::Canvas);
                    handle(canvas, on(corner), 6.0, focus, edge);
                }
            }
            *seen.borrow_mut() = Stage { boxes, size, scale };
        }
    }
}
