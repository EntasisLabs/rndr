//! Flip cards and split-flap displays: content turned over in perspective.
//!
//! Each turning sheet carries a [`Perspective`] that motion animates with
//! [`Prop::RotateX`] or [`Prop::RotateY`]. A sheet that faces away is
//! [`Hidden`](rndr_core::Hidden): out of layout, paint, hit testing, the tab
//! order and the accessibility tree. [`turn_sheets`] keeps that true each
//! frame as the turns run, so a card's far side is inert while it is away
//! and comes back as it turns to the viewer.

use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, PI};

use rndr_core::motion::{self, Anim, Curve, Easing, Prop};
use rndr_core::{
    set_parent, Absolute, AccessMark, AccessRole, Align, Backface, Component, Entity, Hidden,
    IgnorePointer, Label, Layout, Perspective, Semantics, Size, World,
};
use rndr_ui::{Corner, Token, Typography, UiError, UiRecipe, UiStyle, UiTheme};

use super::{is_within_focus, Kind, Slot, Tree};
use crate::element::{flap_steps, FlipAxis, FlipCard, SplitFlap, Stack};
use crate::style::Style;
use crate::tree::Content;

/// A card turning over.
const TURN: Anim = Anim::new(Curve::tween(0.5, Easing::EaseInOut));
/// A split-flap card's top half folding down to the split: long enough to
/// see it swing about the hinge.
const FOLD: f32 = 0.2;
/// Its new bottom half landing over the old one.
const LAND: f32 = 0.2;
/// How far into the fold the land starts, so the two overlap as on a real
/// board.
const LAND_AFTER: f32 = 0.12;
/// Between one character and the next when a card rolls through them. A
/// little under a whole flip, so a rolling card is always moving.
const STEP: f64 = 0.26;
/// Between neighbouring changed cards starting, left first.
const STAGGER: f64 = 0.05;

/// A sheet that turns: hidden while it faces away.
#[derive(Clone, Copy, Debug)]
struct Sheet;
impl Component for Sheet {}

/// Whether a flip card was last shown flipped, and about which axis.
#[derive(Clone, Copy, Debug)]
struct Flip {
    flipped: bool,
    axis: FlipAxis,
}
impl Component for Flip {}

/// Hide each turning sheet that faces away, and show it again when it
/// turns back. Focus in a sheet that turns away is let go.
pub(crate) fn turn_sheets(world: &mut World) {
    fit_turns(world);
    for entity in world.entities_with::<Sheet>() {
        let shows = world
            .get::<Perspective>(entity)
            .is_none_or(Perspective::shows);
        let hidden = world.has::<Hidden>(entity);
        if shows && hidden {
            world.remove::<Hidden>(entity);
        } else if !shows && !hidden {
            if is_within_focus(world, entity) {
                rndr_core::release_focus(world);
            }
            world.insert(entity, Hidden);
        }
    }
}

/// A turning entity that must never draw past its own layout rect: each
/// frame it is scaled about its middle just enough that its turned
/// corners stay inside. A parent's clip would otherwise cut the near edge,
/// which grows as it comes toward the viewer.
#[derive(Clone, Copy, Debug)]
pub(super) struct Fit;
impl Component for Fit {}

/// The scale about its middle that keeps `rect`, turned by `turn`, inside
/// `rect`: `1.0` when it already fits. A corner at or behind the viewer
/// cannot be placed, so nothing is drawn there to fit.
pub(super) fn fit_scale(rect: rndr_core::Rect, turn: &Perspective) -> f32 {
    if turn.is_identity() || rect.w <= 0.0 || rect.h <= 0.0 {
        return 1.0;
    }
    let h = turn.homography(rect);
    let (cx, cy) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    let (mut dx, mut dy) = (0.0_f32, 0.0_f32);
    for corner in [
        [rect.x, rect.y],
        [rect.x + rect.w, rect.y],
        [rect.x, rect.y + rect.h],
        [rect.x + rect.w, rect.y + rect.h],
    ] {
        let Some([x, y]) = rndr_core::homography::project(h, corner) else {
            continue;
        };
        dx = dx.max((x - cx).abs());
        dy = dy.max((y - cy).abs());
    }
    let fit = |half: f32, reach: f32| if reach > half { half / reach } else { 1.0 };
    fit(rect.w / 2.0, dx).min(fit(rect.h / 2.0, dy))
}

/// Scale each [`Fit`] entity for the turn it is drawn at this frame.
fn fit_turns(world: &mut World) {
    for entity in world.entities_with::<Fit>() {
        // A face hidden while it faced away has no rect of its own yet as
        // it comes round; it has its card's.
        let rect = world.get::<rndr_core::Rect>(entity).copied().or_else(|| {
            let parent = world.get::<rndr_core::Parent>(entity)?.entity;
            world.get::<rndr_core::Rect>(parent).copied()
        });
        let (Some(rect), Some(mut turn)) = (rect, world.get::<Perspective>(entity).copied()) else {
            continue;
        };
        // The turn as motion presents it this frame, not as last drawn.
        if let Some(x) = motion::value(world, entity, Prop::RotateX) {
            turn.rotate_x = x;
        }
        if let Some(y) = motion::value(world, entity, Prop::RotateY) {
            turn.rotate_y = y;
        }
        let scale = fit_scale(rect, &turn);
        let now = motion::value(world, entity, Prop::Scale).unwrap_or(1.0);
        if (now - scale).abs() > 1.0e-4 {
            motion::set(world, entity, Prop::Scale, scale);
        }
    }
}

/// The turn a sheet rests at, about `axis`.
fn rest(face: bool, flipped: bool) -> f32 {
    match (face, flipped) {
        // The front turns away forward; the back comes round behind it.
        (true, false) => 0.0,
        (true, true) => PI,
        (false, false) => -PI,
        (false, true) => 0.0,
    }
}

/// A flip card's front and back, as mounted.
fn faces(slots: &[(&'static str, Slot)]) -> Option<(Entity, Entity)> {
    let find = |name| {
        slots.iter().find_map(|(n, s)| match s {
            Slot::One(node) if *n == name => Some(node.entity),
            _ => None,
        })
    };
    Some((find("front")?, find("back")?))
}

/// Put a sheet at `angle` about `axis` now, with no motion.
fn place_sheet(world: &mut World, entity: Entity, axis: FlipAxis, angle: f32, origin: [f32; 2]) {
    let mut turn = Perspective::FLAT
        .with_origin(origin[0], origin[1])
        .with_backface(Backface::Hidden);
    match axis {
        FlipAxis::Horizontal => turn.rotate_y = angle,
        FlipAxis::Vertical => turn.rotate_x = angle,
    }
    motion::set(world, entity, Prop::RotateX, turn.rotate_x);
    motion::set(world, entity, Prop::RotateY, turn.rotate_y);
    world.insert(entity, turn);
    world.insert(entity, Sheet);
    if turn.shows() {
        world.remove::<Hidden>(entity);
    } else {
        world.insert(entity, Hidden);
    }
}

impl<A: Clone + 'static> Tree<A> {
    /// A column of the two faces, of which only the one facing the viewer is
    /// shown. A new `flipped` turns both; the far face's paths are dropped
    /// at once, and it takes no pointer while it turns away.
    pub(super) fn flip_card(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        (style, slots): (&mut Style, &mut Vec<(&'static str, Slot)>),
        card: FlipCard<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let named = |name| {
            card.slots
                .iter()
                .filter(|s| s.name == name && matches!(s.content, Content::One(_)))
                .count()
                == 1
        };
        if card.slots.len() != 2 || !named("front") || !named("back") {
            return Err(UiError::InvalidProps);
        }
        let (flipped, axis) = (card.flipped, card.axis);
        let stack = Stack {
            gap: 0.0,     // design-lint: One face shows at a time.
            padding: 0.0, // design-lint: The faces bring their own padding.
            align: rndr_core::Items::default(),
            justify: rndr_core::Justify::default(),
            width: Size::Fill,
            height: Size::Hug,
            instant: false,
            style: Style::new(),
            slots: card.slots,
        };
        let entity = self.stack(
            world,
            parent,
            old,
            Kind::FlipCard,
            (style, slots),
            stack,
            path,
        )?;
        let was = world.get::<Flip>(entity).copied();
        world.insert(entity, Flip { flipped, axis });
        let changed = was.is_none_or(|w| w.axis != axis || w.flipped != flipped);
        // Both faces turn together, kept half a turn apart, when both were
        // there before; a face new to the card is put in place at once.
        let (front, back) = faces(slots).ok_or(UiError::InvalidProps)?;
        let turn = was.is_some_and(|w| w.flipped != flipped && w.axis == axis)
            && world.has::<Sheet>(front)
            && world.has::<Sheet>(back);
        if turn {
            let (out, inc) = if flipped {
                (front, back)
            } else {
                (back, front)
            };
            let about = match axis {
                FlipAxis::Horizontal => motion::FlipAxis::Y,
                FlipAxis::Vertical => motion::FlipAxis::X,
            };
            motion::flip(world, out, inc, about, flipped, TURN);
        }
        for (name, slot) in slots.iter() {
            let Slot::One(node) = slot else { continue };
            let face = *name == "front";
            let face_entity = node.entity;
            let shown = face != flipped;
            let fresh = !world.has::<Sheet>(face_entity);
            if !turn && (fresh || changed) {
                place_sheet(world, face_entity, axis, rest(face, flipped), [0.5, 0.5]);
            }
            world.insert(face_entity, Fit);
            if shown {
                world.remove::<IgnorePointer>(face_entity);
            } else {
                world.insert(face_entity, IgnorePointer);
                if is_within_focus(world, face_entity) {
                    rndr_core::release_focus(world);
                }
                // The far face's paths press nothing.
                let at = super::accordion::join(path, name);
                let under = format!("{at}/");
                self.paths.retain(|p, _| p != &at && !p.starts_with(&under));
            }
        }
        Ok(entity)
    }

    /// A row of split-flap cards showing `flap`'s value. A new value queues
    /// each changed card's way to its new character; [`turn_flaps`] flips
    /// them in turn.
    pub(super) fn split_flap(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        flap: SplitFlap,
    ) -> Result<Entity, UiError> {
        let shown = flap.shown();
        if shown.is_empty() {
            return Err(UiError::InvalidProps);
        }
        let entity = match old {
            Some(entity) => entity,
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let entity = world.spawn((
                    Layout {
                        gap: rndr_ui::Space::X4.points(),
                        width: Size::Hug,
                        height: Size::Hug,
                        ..Layout::row()
                    },
                    AccessMark(AccessRole::Label),
                ));
                set_parent(world, entity, parent);
                entity
            }
        };
        let value: String = flap.value.clone();
        world.insert(
            entity,
            Semantics {
                name: Some(value),
                ..Semantics::default()
            },
        );
        let now = now(world);
        let mut board = world.remove::<Board>(entity);
        let size = cell_size(world);
        match &mut board {
            Some(board) if board.cells.len() == shown.len() && board.size == size => {
                // Changed cards start one after another; still ones wait
                // for nothing.
                let mut k = 0.0;
                for (cell, to) in board.cells.iter_mut().zip(&shown) {
                    if cell.go(*to, flap.cycle, now + k * STAGGER) {
                        k += 1.0;
                    }
                }
            }
            _ => {
                // New cards, right-aligned on the old ones so a value that
                // grows a figure rolls each place from what it showed.
                let before: Vec<char> = board
                    .take()
                    .map(|b| {
                        let chars = b.cells.iter().map(|c| c.target()).collect();
                        b.cells.into_iter().for_each(|c| c.drop(world));
                        chars
                    })
                    .unwrap_or_default();
                let first = before.is_empty();
                let mut cells = Vec::new();
                let mut k = 0.0;
                for (i, to) in shown.iter().enumerate() {
                    let from = (before.len() + i)
                        .checked_sub(shown.len())
                        .and_then(|at| before.get(at).copied());
                    let start = if first { *to } else { from.unwrap_or(' ') };
                    let mut cell = Cell::build(world, entity, start, size);
                    if cell.go(*to, flap.cycle, now + k * STAGGER) {
                        k += 1.0;
                    }
                    cells.push(cell);
                }
                board = Some(Board { cells, size });
            }
        }
        if let Some(board) = board {
            world.insert(entity, board);
        }
        Ok(entity)
    }
}

/// Motion time now, in seconds.
fn now(world: &World) -> f64 {
    world
        .resource::<rndr_core::Time>()
        .map_or(0.0, |t| t.now.as_secs_f64())
}

/// A card's width and height: wide enough for any figure or capital in the
/// title type, so every card is the same width.
fn cell_size(world: &World) -> [f32; 2] {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let text = theme.typography(Typography::Title);
    let line = text.size * text.line_height.unwrap_or(1.25);
    let pad = rndr_ui::Space::X8.points();
    // Odd, so the halves either side of the one-point split are whole.
    let h = (line + pad).round();
    let h = if h as i32 % 2 == 0 { h + 1.0 } else { h };
    [(text.size * 0.72 + pad).round(), h]
}

/// A split-flap display's cards.
#[derive(Clone, Debug)]
struct Board {
    cells: Vec<Cell>,
    size: [f32; 2],
}
impl Component for Board {}

/// One half of a card: a clipped box and the label in it.
#[derive(Clone, Copy, Debug)]
struct Half {
    root: Entity,
    label: Entity,
}

/// One card: the halves at rest, the two flaps that turn over them, what it
/// shows and the characters still to come.
#[derive(Clone, Debug)]
struct Cell {
    root: Entity,
    top: Half,
    bottom: Half,
    /// The old top half, folding down about the split.
    fold: Half,
    /// The new bottom half, landing over the old one.
    land: Half,
    shows: char,
    queue: VecDeque<char>,
    next: f64,
}

impl Cell {
    fn build(world: &mut World, board: Entity, ch: char, [w, h]: [f32; 2]) -> Self {
        let root = world.spawn((Layout {
            width: Size::Px(w),
            height: Size::Px(h),
            ..Layout::column()
        },));
        set_parent(world, root, board);
        let cell_root = root;
        // A hairline split between the halves.
        let split = 1.0; // design-lint: The hairline between a card's halves.
        let half_h = (h - split) / 2.0;
        let bottom_at = half_h + split;
        let half = |world: &mut World, top: f32, shift: f32| {
            let root = world.spawn((
                Layout {
                    width: Size::Px(w),
                    height: Size::Px(half_h),
                    ..Layout::column()
                },
                Absolute {
                    left: Some(0.0),
                    top: Some(top),
                    ..Absolute::default()
                },
                UiRecipe(UiStyle {
                    background: Some(Token::Raised.into()),
                    corner: Some(Corner::Compact),
                    ..UiStyle::default()
                }),
            ));
            set_parent(world, root, cell_root);
            // The whole character, shifted so this half shows its half.
            let frame = world.spawn((
                Layout {
                    width: Size::Px(w),
                    height: Size::Px(h),
                    ..Layout::column()
                },
                Absolute {
                    left: Some(0.0),
                    top: Some(shift),
                    ..Absolute::default()
                },
                Align::center(),
            ));
            set_parent(world, frame, root);
            let label = world.spawn((
                Layout {
                    width: Size::Hug,
                    ..Layout::column()
                },
                Label::new(ch.to_string()).overflow(rndr_core::TextOverflow::Visible),
                rndr_core::LabelBox::CONTENT,
                UiRecipe(UiStyle {
                    foreground: Some(Token::Text.into()),
                    typography: Some(Typography::Title),
                    ..UiStyle::default()
                }),
            ));
            set_parent(world, label, frame);
            Half { root, label }
        };
        let top = half(world, 0.0, 0.0);
        let bottom = half(world, bottom_at, -bottom_at);
        let land = half(world, bottom_at, -bottom_at);
        let fold = half(world, 0.0, 0.0);
        // At rest both flaps lie edge-on, out of sight.
        place_sheet(world, fold.root, FlipAxis::Vertical, -FRAC_PI_2, [0.5, 1.0]);
        place_sheet(world, land.root, FlipAxis::Vertical, 0.0, [0.5, 0.0]);
        Self {
            root,
            top,
            bottom,
            fold,
            land,
            shows: ch,
            queue: VecDeque::new(),
            next: 0.0,
        }
    }

    /// The character it ends on.
    fn target(&self) -> char {
        self.queue.back().copied().unwrap_or(self.shows)
    }

    /// Head for `to`, the first flip no sooner than `at`. Whether it had
    /// somewhere new to go.
    fn go(&mut self, to: char, cycle: bool, at: f64) -> bool {
        if self.target() == to {
            return false;
        }
        let from = self.target();
        let idle = self.queue.is_empty();
        self.queue.extend(flap_steps(from, to, cycle));
        if idle {
            self.next = self.next.max(at);
        }
        true
    }

    /// Flip from what it shows to `to`, or with `animate` false, show it.
    fn flip(&mut self, world: &mut World, to: char, animate: bool) {
        let from = std::mem::replace(&mut self.shows, to);
        let text = |world: &mut World, half: Half, ch: char| {
            if let Some(label) = world.get_mut::<Label>(half.label) {
                label.text = ch.to_string();
            }
        };
        text(world, self.top, to);
        text(world, self.land, to);
        if !animate {
            text(world, self.bottom, to);
            place_sheet(
                world,
                self.fold.root,
                FlipAxis::Vertical,
                -FRAC_PI_2,
                [0.5, 1.0],
            );
            place_sheet(world, self.land.root, FlipAxis::Vertical, 0.0, [0.5, 0.0]);
            return;
        }
        // The old top half stands over the new one, then folds down to the
        // split; the new bottom half stands out from the split, then lands
        // over the old one.
        text(world, self.fold, from);
        text(world, self.bottom, from);
        place_sheet(world, self.fold.root, FlipAxis::Vertical, 0.0, [0.5, 1.0]);
        place_sheet(
            world,
            self.land.root,
            FlipAxis::Vertical,
            FRAC_PI_2,
            [0.5, 0.0],
        );
        let fold = Anim::new(Curve::tween(FOLD, Easing::EaseIn));
        let land = Anim::new(Curve::tween(LAND, Easing::EaseOut)).delay(LAND_AFTER);
        motion::animate(world, self.fold.root, Prop::RotateX, -FRAC_PI_2, fold);
        motion::animate(world, self.land.root, Prop::RotateX, 0.0, land);
    }

    fn drop(self, world: &mut World) {
        rndr_core::despawn(world, self.root);
    }
}

/// Flip each split-flap card whose next character is due. Under reduced
/// motion a card goes straight to its last character.
pub(crate) fn turn_flaps(world: &mut World) {
    let now = now(world);
    let reduced = motion::reduced_motion(world);
    for entity in world.entities_with::<Board>() {
        let Some(mut board) = world.remove::<Board>(entity) else {
            continue;
        };
        for cell in &mut board.cells {
            if reduced {
                let last = cell.queue.back().copied();
                cell.queue.clear();
                if let Some(last) = last {
                    cell.flip(world, last, false);
                }
                continue;
            }
            if now + 1e-6 < cell.next {
                continue;
            }
            if let Some(next) = cell.queue.pop_front() {
                cell.flip(world, next, true);
                cell.next = now + STEP;
            }
        }
        world.insert(entity, board);
    }
}

#[cfg(test)]
mod tests {
    use super::{fit_scale, Perspective};
    use rndr_core::{homography::project, Rect, Transform};

    /// Every corner of `rect` turned by `turn`, then scaled by the fit,
    /// lands inside `rect`, at every angle from flat to a half turn, about
    /// either axis and from the middle or an edge.
    #[test]
    fn a_fitted_turn_stays_inside_its_rect_at_every_angle() {
        let rects = [
            Rect {
                x: 16.0,
                y: 164.0,
                w: 608.0,
                h: 136.0,
            },
            Rect {
                x: 0.0,
                y: 0.0,
                w: 120.0,
                h: 480.0,
            },
            Rect {
                x: 10.0,
                y: 20.0,
                w: 24.0,
                h: 17.0,
            },
        ];
        for rect in rects {
            for origin in [[0.5, 0.5], [0.0, 0.5], [0.5, 1.0]] {
                for step in 0..=64 {
                    let angle = std::f32::consts::PI * step as f32 / 64.0;
                    for turn in [Perspective::rotate_x(angle), Perspective::rotate_y(angle)] {
                        let turn = turn.with_origin(origin[0], origin[1]);
                        let s = fit_scale(rect, &turn);
                        assert!(s > 0.0 && s <= 1.0, "{s}");
                        let m = Transform {
                            scale: [s, s],
                            ..Transform::IDENTITY
                        }
                        .matrix(rect);
                        let h = turn.homography(rect);
                        for corner in [
                            [rect.x, rect.y],
                            [rect.x + rect.w, rect.y],
                            [rect.x, rect.y + rect.h],
                            [rect.x + rect.w, rect.y + rect.h],
                        ] {
                            let Some([x, y]) = project(h, corner) else {
                                continue;
                            };
                            let (x, y) = (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
                            let ok = x >= rect.x - 1e-2
                                && x <= rect.x + rect.w + 1e-2
                                && y >= rect.y - 1e-2
                                && y <= rect.y + rect.h + 1e-2;
                            assert!(ok, "{rect:?} {turn:?}: ({x}, {y})");
                        }
                    }
                }
            }
        }
        // Flat, nothing is scaled.
        assert_eq!(fit_scale(rects[0], &Perspective::FLAT), 1.0);
    }
}
