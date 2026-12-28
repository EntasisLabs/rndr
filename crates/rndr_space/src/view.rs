//! A scene in an application: a component that takes input, keeps a
//! [`Travel`] and publishes a [`Frame`] each update.
//!
//! Any number of views can be shown at once. Each has its own scene, camera,
//! focus and input; nothing is shared between them.

use crate::curve::mix;
use crate::frame::{Frame, REACH};
use crate::scene::{Id, Scene};
use crate::travel::{Route, Travel};
use rndr_core::{
    interaction_visible, set_parent, AccessCommandResult, AccessOverlayActivate, App, Component,
    CursorStyle, EffectSlot, Entity, Focusable, Input, KeyEvent, KeyNavigation, Layout, LogicalKey,
    MotionWatch, NamedKey, Parent, Plugin, PointerButton, Rect, Schedule, Semantics, Size,
    SurfaceSlot, World,
};
use rndr_paint::items::{self, Nav};
use rndr_paint::labels::{self, Clear, Want};
use rndr_paint::{pan_zoom, Canvas, CanvasPainter, CanvasRegistry, Path, Stroke};
use std::sync::{Arc, Mutex};

/// Logical points a press moves before it is a drag. It stays one, however
/// close to where it began it ends.
const DRAG_SLOP: f32 = 4.0;
/// How quickly a label moves to another side of its point, per second.
const GLIDE: f32 = 14.0;
/// Radians the scene turns per point dragged.
const TURN: f32 = 0.008;
/// Radians the scene turns per arrow key.
const KEY_TURN: f32 = 0.16;

/// How the renderer managed to draw a view, from [`SpaceView::picture`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Picture {
    /// Not drawn yet, or the `gpu` feature isn't drawing it.
    #[default]
    Pending,
    /// As intended, in high dynamic range.
    Full,
    /// In 8-bit color, on a device without half-float targets. Bright
    /// crossings clip and glows are shorter.
    Reduced,
    /// This device can't draw it. Show something else; projection, picking
    /// and accessibility still work.
    Unsupported,
}

/// What a view and its renderer share.
#[derive(Default)]
pub(crate) struct Shared {
    pub frame: Option<Arc<Frame>>,
    pub picture: Picture,
}

pub(crate) type Feed = Arc<Mutex<Shared>>;

/// The entities [`SpaceView::spawn`] makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    /// Carries the [`SpaceView`]. Place, size, hide or despawn this one.
    pub view: Entity,
    /// Its child in front of the picture, which has the keyboard's focus.
    /// Give labels this parent: a press on one still reaches the view.
    /// Something with input of its own, such as a card, belongs outside.
    pub surface: Entity,
}

/// A label to place beside a point, for [`SpaceView::place_labels`].
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    id: Id,
    size: [f32; 2],
    toward: [f32; 2],
    must: bool,
}

impl Tag {
    /// A label of `size` logical points for the point called `id`.
    pub fn new(id: impl Into<Id>, size: [f32; 2]) -> Self {
        Self {
            id: id.into(),
            size,
            toward: [1.0, 0.0],
            must: false,
        }
    }

    /// The side of the point to try first, such as `[1.0, -1.0]` for up and
    /// to the right.
    pub fn toward(mut self, toward: [f32; 2]) -> Self {
        self.toward = toward;
        self
    }

    /// Placed before the others, which give way to it.
    pub fn first(mut self) -> Self {
        self.must = true;
        self
    }
}

#[derive(Clone, Debug)]
struct Press {
    from: [f32; 2],
    last: [f32; 2],
    dragged: bool,
    /// What was under it. Letting go chooses this or nothing.
    on: Option<Id>,
}

/// Where a label is.
#[derive(Clone, Debug)]
struct Tagged {
    id: Id,
    rect: Rect,
    /// The side of its point it is on, or on its way to.
    toward: [f32; 2],
    /// Its top left from its point, eased so changing sides is a move.
    offset: [f32; 2],
}

/// A scene shown in a slot. See [`spawn`](Self::spawn).
pub struct SpaceView {
    name: String,
    scene: Arc<Scene>,
    /// Where it is and where it is going. Changes made during
    /// [`Schedule::Update`] show the same frame.
    pub travel: Travel,
    slot: u64,
    surface: Entity,
    feed: Feed,
    frame: Option<Arc<Frame>>,
    cursor: Option<Id>,
    hovered: Option<Id>,
    press: Option<Press>,
    wheel: f32,
    chosen: Vec<Id>,
    /// Something was chosen, or a label is moving, since the last update.
    fresh: bool,
    tags: Vec<Tagged>,
    /// How much of the way to a new side labels go this frame.
    glide: f32,
}

impl Component for SpaceView {}

/// Slot ids given out, and the views that still hold one.
#[derive(Default)]
struct Slots {
    given: u64,
    held: Vec<(Entity, u64)>,
}

/// Slot ids nothing else is likely to pick: "space" in ASCII, then a count.
const FIRST_SLOT: u64 = 0x7370_6163_6500_0000;

impl SpaceView {
    /// Shows `scene`, travelling along `route`, in a new pair of entities
    /// that fill their parent. `name` is what a screen reader calls it.
    ///
    /// Needs [`SpacePlugin`]; drawing it needs `gpu::SpaceRenderer` too.
    pub fn spawn(world: &mut World, name: impl Into<String>, scene: Scene, route: Route) -> Space {
        if world.resource::<Slots>().is_none() {
            world.insert_resource(Slots::default());
        }
        let slots = world.resource_mut::<Slots>().expect("inserted above");
        let slot = FIRST_SLOT + slots.given;
        slots.given += 1;
        let fill = Layout {
            width: Size::Fill,
            height: Size::Fill,
            min_width: 0.0,
            min_height: 0.0,
            ..Layout::column()
        };
        let name = name.into();
        let surface = world.spawn((
            fill,
            SurfaceSlot { id: slot },
            Focusable,
            KeyNavigation(on_key),
            AccessOverlayActivate(on_access),
        ));
        world.insert(
            surface,
            Semantics {
                name: Some(name.clone()),
                ..Semantics::default()
            },
        );
        // Animated until the first update has seen a laid-out slot.
        let view = world.spawn((fill, EffectSlot::new(slot).animated()));
        set_parent(world, surface, view);
        if let Some(slots) = world.resource_mut::<Slots>() {
            slots.held.push((view, slot));
        }
        if world.resource::<CanvasRegistry>().is_none() {
            world.insert_resource(CanvasRegistry::new());
        }
        if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
            registry.insert(slot, FocusRing { view, surface });
        }
        world.insert(
            view,
            Self {
                name,
                scene: Arc::new(scene),
                travel: Travel::new(route),
                slot,
                surface,
                feed: Feed::default(),
                frame: None,
                cursor: None,
                hovered: None,
                press: None,
                wheel: 0.0,
                chosen: Vec::new(),
                fresh: false,
                tags: Vec::new(),
                glide: 1.0,
            },
        );
        Space { view, surface }
    }

    /// What a screen reader calls it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What it shows.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// The id its effect and surface slots share.
    pub fn slot(&self) -> u64 {
        self.slot
    }

    /// Shows changed data in place. The camera stays where it is and the
    /// focus stays on its point, wherever that is in the new list. Focus,
    /// hover, a held press and unread choices are dropped for points that
    /// are gone.
    pub fn set_scene(&mut self, scene: Scene) {
        self.scene = Arc::new(scene);
        let scene = &self.scene;
        let gone = |id: &Id| scene.point(id).is_none();
        self.travel.rescene(scene);
        self.chosen.retain(|id| !gone(id));
        self.tags.retain(|tag| !gone(&tag.id));
        self.cursor = self.cursor.take().filter(|id| !gone(id));
        self.hovered = self.hovered.take().filter(|id| !gone(id));
        if let Some(press) = &mut self.press {
            if press.on.as_ref().is_some_and(gone) {
                press.dragged = true;
            }
        }
    }

    /// Shows something else: `scene` from the start of `route`, with nothing
    /// focused, held or chosen.
    pub fn show(&mut self, scene: Scene, route: Route) {
        let paused = self.travel.paused();
        self.scene = Arc::new(scene);
        self.travel = Travel::new(route);
        self.travel.set_paused(paused);
        self.cursor = None;
        self.hovered = None;
        self.press = None;
        self.wheel = 0.0;
        self.chosen.clear();
        self.tags.clear();
    }

    /// The latest projection. `None` until the slot is laid out.
    pub fn frame(&self) -> Option<&Arc<Frame>> {
        self.frame.as_ref()
    }

    /// The point under the pointer, or under a press that began on it.
    pub fn hovered(&self) -> Option<&Id> {
        self.hovered.as_ref()
    }

    /// The point the keyboard and assistive technology are on.
    pub fn cursor(&self) -> Option<&Id> {
        self.cursor.as_ref()
    }

    /// How the renderer managed to draw it last.
    pub fn picture(&self) -> Picture {
        lock(&self.feed).picture
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn feed(&self) -> Feed {
        self.feed.clone()
    }

    /// Chooses the point called `id` and flies to it, just as a click, Enter
    /// or a screen reader does. `false`, and nothing happens, when the scene
    /// has no such point.
    pub fn choose(&mut self, id: &str) -> bool {
        let Some(at) = self.scene.position(id) else {
            return false;
        };
        let id = Id::from(id);
        self.travel.fly_to(&id, at);
        self.cursor = Some(id.clone());
        self.chosen.push(id);
        self.fresh = true;
        true
    }

    /// Points chosen since the last call, oldest first.
    pub fn take_chosen(&mut self) -> Vec<Id> {
        std::mem::take(&mut self.chosen)
    }

    /// Finds room for labels beside their points, in logical points from the
    /// slot's top left: inside the slot, off every other label and point, off
    /// `keep_clear`, and off strands where some side is. In the order given;
    /// `None` where a point can't be chosen or there's no room.
    ///
    /// Call it once a frame after the view updates, from a
    /// [`Schedule::Layout`] system. Labels hold their sides while the camera
    /// moves, as far as there's room, then glide to the best ones. A label's
    /// box chooses its point from then on.
    pub fn place_labels(&mut self, tags: &[Tag], keep_clear: &[Rect]) -> Vec<Option<Rect>> {
        let Some(frame) = self.frame.clone() else {
            return vec![None; tags.len()];
        };
        let moving = self.travel.moving() || self.press.is_some();
        let mut wants = Vec::new();
        let mut asked = Vec::new();
        for (n, tag) in tags.iter().enumerate() {
            let Some(p) = frame.point(&tag.id).filter(|p| frame.choosable(p)) else {
                continue;
            };
            // On the move it holds the side it is on. Once settled the side
            // asked for wins, so one view always has one arrangement.
            let toward = self
                .tags
                .iter()
                .find(|t| moving && t.id == tag.id)
                .map_or(tag.toward, |t| t.toward);
            let mut want = Want::new(tag.size, p.at, p.radius + 6.0, toward);
            want.must = tag.must;
            wants.push(want);
            asked.push(n);
        }
        let clear = Clear {
            frame: frame.size(),
            boxes: keep_clear.to_vec(),
            dots: frame
                .points()
                .iter()
                .filter(|p| frame.choosable(p))
                .map(|p| (p.at, p.radius))
                .collect(),
            lines: frame.lines(),
        };
        let mut placed = vec![None; tags.len()];
        let before = std::mem::take(&mut self.tags);
        let spots = labels::place(&wants, &clear);
        for ((n, want), spot) in asked.into_iter().zip(&wants).zip(spots) {
            let Some(spot) = spot else {
                continue;
            };
            let id = &tags[n].id;
            let goal = [spot.x - want.at[0], spot.y - want.at[1]];
            let mut offset = before
                .iter()
                .find(|t| t.id == *id)
                .map_or(goal, |t| t.offset);
            for (offset, goal) in offset.iter_mut().zip(goal) {
                *offset = mix(*offset, goal, self.glide);
                if (*offset - goal).abs() < 0.25 {
                    *offset = goal;
                }
            }
            self.fresh |= offset != goal;
            let rect = Rect {
                x: want.at[0] + offset[0],
                y: want.at[1] + offset[1],
                ..spot
            };
            self.tags.push(Tagged {
                id: id.clone(),
                rect,
                toward: side_of(&spot, want.at),
                offset,
            });
            // On whole points, so text stays crisp as the camera moves.
            placed[n] = Some(Rect {
                x: rect.x.round(),
                y: rect.y.round(),
                ..rect
            });
        }
        placed
    }

    fn pick(&self, at: [f32; 2]) -> Option<Id> {
        if !self.travel.is_open() {
            return None;
        }
        let tags: Vec<(Id, Rect)> = self.tags.iter().map(|t| (t.id.clone(), t.rect)).collect();
        self.frame.as_ref()?.pick_with(at, &tags).cloned()
    }

    /// Whether the person can turn the scene from here.
    fn turns(&self) -> bool {
        self.travel.focus().is_none()
            && (!self.travel.is_open() || self.travel.route().turn_inside > 0.0)
    }

    /// A press and release in one place.
    fn click(&mut self, on: Option<Id>, at: [f32; 2]) {
        match on {
            // The same point still has to be there; another that has moved
            // under the pointer since is not what was pressed.
            Some(id) => {
                if self.pick(at).as_ref() == Some(&id) {
                    self.choose(&id);
                }
            }
            None if self.travel.focus().is_some() || self.travel.is_open() => {
                self.travel.back();
            }
            None => self.travel.enter(),
        }
    }

    fn point(&mut self, input: &Input, at: Option<[f32; 2]>, pressed: Option<[f32; 2]>) {
        let pointer = &input.pointer;
        if let Some(from) = pressed {
            self.press = Some(Press {
                from,
                last: from,
                dragged: false,
                on: self.pick(from),
            });
        }
        if let (Some(at), Some(press)) = (at, &mut self.press) {
            press.dragged |= (at[0] - press.from[0]).hypot(at[1] - press.from[1]) > DRAG_SLOP;
            if press.dragged {
                let by = [at[0] - press.last[0], at[1] - press.last[1]];
                press.last = at;
                // Dragging right brings the left side round, as if the hand
                // were on the front of the scene.
                self.travel.turn(-by[0] * TURN, by[1] * TURN);
            }
        }
        if pointer.released || !pointer.down {
            if let Some(press) = self.press.take() {
                if let Some(at) = at.filter(|_| pointer.released && !press.dragged) {
                    self.click(press.on, at);
                }
            }
        }
        self.hovered = match &self.press {
            Some(press) => press.on.clone().filter(|_| !press.dragged),
            None => at.and_then(|at| self.pick(at)),
        };
    }

    fn key(&mut self, event: &KeyEvent) -> bool {
        if event.released {
            return false;
        }
        let LogicalKey::Named(key) = &event.logical else {
            return false;
        };
        match key {
            NamedKey::Space => {
                if !event.repeat {
                    self.travel.set_paused(!self.travel.paused());
                }
                return true;
            }
            NamedKey::Escape => return self.travel.back(),
            _ => {}
        }
        if self.travel.focus().is_some() {
            return match key {
                NamedKey::ArrowUp => self.travel.back(),
                NamedKey::ArrowDown | NamedKey::ArrowLeft | NamedKey::ArrowRight => true,
                NamedKey::Enter => true,
                _ => false,
            };
        }
        if self.travel.is_open() {
            let Some(frame) = self.frame.clone() else {
                return false;
            };
            return match items::navigate(&frame.items(), self.cursor.as_ref(), event) {
                Some(Nav::Focus(id)) => {
                    self.cursor = Some(id);
                    true
                }
                Some(Nav::Activate(id)) => self.choose(&id),
                Some(Nav::Stay) => true,
                Some(Nav::Leave) | None => false,
            };
        }
        match key {
            NamedKey::ArrowLeft => self.travel.turn(KEY_TURN, 0.0),
            NamedKey::ArrowRight => self.travel.turn(-KEY_TURN, 0.0),
            NamedKey::ArrowDown | NamedKey::Enter => self.travel.enter(),
            NamedKey::ArrowUp => {
                self.travel.back();
            }
            _ => return false,
        }
        true
    }
}

/// The compass side of `at` that `rect` is on.
fn side_of(rect: &Rect, at: [f32; 2]) -> [f32; 2] {
    let side = |lo: f32, len: f32, at: f32| {
        if lo >= at {
            1.0
        } else if lo + len <= at {
            -1.0
        } else {
            0.0
        }
    };
    [side(rect.x, rect.w, at[0]), side(rect.y, rect.h, at[1])]
}

pub(crate) fn lock(feed: &Feed) -> std::sync::MutexGuard<'_, Shared> {
    feed.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Runs every [`SpaceView`]: input, travel and projection.
///
/// Views update in [`Schedule::PostUpdate`], so anything the host changes in
/// [`Schedule::Update`] shows the same frame, and a [`Schedule::Layout`]
/// system can place labels by the result. Add it after `UiPlugin`, so the
/// wheel reaches a view before the scroll areas around it.
pub struct SpacePlugin;

impl Plugin for SpacePlugin {
    fn build(self, app: &mut App) {
        // Hover follows the pointer without a button held.
        app.world_mut()
            .insert_resource(MotionWatch { active: true });
        app.add_system_front(Schedule::Input, take_wheel);
        app.add_system(Schedule::PostUpdate, update);
        app.add_system(Schedule::Render, catch_up);
    }
}

fn views(world: &World) -> Vec<Entity> {
    world.entities_with::<SpaceView>()
}

/// Where the pointer is over `view`, if nothing covers it there.
fn over(world: &World, view: &SpaceView, at: [f32; 2]) -> Option<[f32; 2]> {
    let rect = world.get::<Rect>(view.surface)?;
    let inside = rect.contains(at[0], at[1])
        && interaction_visible(world, view.surface)
        && !pan_zoom::covered(world, view.slot, at);
    inside.then_some([at[0] - rect.x, at[1] - rect.y])
}

/// Claims the wheel for the view under the pointer, before any scroll area
/// around it takes it.
fn take_wheel(world: &mut World) {
    let Some((at, scroll)) = world
        .resource::<Input>()
        .map(|i| (i.pointer.position, i.scroll))
    else {
        return;
    };
    if scroll[1] == 0.0 {
        return;
    }
    let under = views(world).into_iter().find(|e| {
        world
            .get::<SpaceView>(*e)
            .is_some_and(|view| over(world, view, at).is_some())
    });
    let Some(view) = under.and_then(|e| world.get_mut::<SpaceView>(e)) else {
        return;
    };
    view.wheel -= scroll[1];
    if let Some(input) = world.resource_mut::<Input>() {
        input.scroll = [0.0; 2];
    }
}

/// Drops the focus rings of views that were despawned.
fn retire(world: &mut World) {
    let held = world
        .resource_mut::<Slots>()
        .map(|s| std::mem::take(&mut s.held));
    let (live, gone): (Vec<_>, Vec<_>) = held
        .unwrap_or_default()
        .into_iter()
        .partition(|(view, _)| world.has::<SpaceView>(*view));
    if let Some(slots) = world.resource_mut::<Slots>() {
        slots.held = live;
    }
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        for (_, slot) in gone {
            registry.remove(slot);
        }
    }
}

fn update(world: &mut World) {
    retire(world);
    let input = world.resource::<Input>().cloned().unwrap_or_default();
    let dt = world
        .resource::<rndr_core::Time>()
        .map_or(0.0, |t| t.delta.as_secs_f32());
    let reduced = rndr_core::motion::reduced_motion(world);
    for entity in views(world) {
        // Taken out while it works, so it can read the world.
        let Some(mut view) = world.remove::<SpaceView>(entity) else {
            continue;
        };
        update_one(world, entity, &mut view, &input, dt, reduced);
        world.insert(entity, view);
    }
}

fn update_one(
    world: &mut World,
    entity: Entity,
    view: &mut SpaceView,
    input: &Input,
    dt: f32,
    reduced: bool,
) {
    let rect = world
        .get::<Rect>(view.surface)
        .copied()
        .filter(|r| r.w >= 1.0 && r.h >= 1.0);
    let Some(rect) = rect.filter(|_| interaction_visible(world, view.surface)) else {
        view.press = None;
        view.hovered = None;
        view.wheel = 0.0;
        return;
    };

    let pointer = &input.pointer;
    let here = over(world, view, pointer.position);
    let held = view.press.is_some();
    let pressed = (pointer.pressed && pointer.button == PointerButton::Left)
        .then(|| over(world, view, pointer.press_at.unwrap_or(pointer.position)))
        .flatten();
    // A press that began here keeps the pointer when it leaves.
    let at = if held || pressed.is_some() {
        Some([pointer.position[0] - rect.x, pointer.position[1] - rect.y])
    } else {
        here
    };
    view.point(input, at, pressed);
    view.travel.wheel(std::mem::take(&mut view.wheel));
    if here.is_some() {
        for gesture in rndr_core::events::<rndr_core::Gesture>(world) {
            if gesture.pinch > 0.0 {
                view.travel.wheel(gesture.pinch.ln() * 360.0);
            }
        }
    }
    view.travel.tick(dt, reduced);
    view.glide = if reduced {
        1.0
    } else {
        1.0 - (-dt * GLIDE).exp()
    };

    let mut shot = view.travel.shot();
    shot.lit = view.hovered.clone();
    let frame = Arc::new(Frame::new(&view.scene, shot, [rect.w, rect.h]));
    let same = view.frame.as_ref().is_some_and(|old| old.same_as(&frame));
    lock(&view.feed).frame = Some(frame.clone());
    view.frame = Some(frame.clone());

    items::publish(world, view.slot, &frame.items(), view.cursor.as_ref());

    let swaying = !reduced && !view.travel.paused() && view.scene.sways();
    // One frame past the last change, so the host sees what was chosen and
    // labels settle; then none until something happens.
    let fresh = std::mem::take(&mut view.fresh);
    let animated = swaying || view.travel.moving() || !same || fresh;
    if let Some(slot) = world.get_mut::<EffectSlot>(entity) {
        slot.animated = animated;
    }

    if at.is_some() {
        let turning = view.turns();
        world.insert_resource(match (&view.press, &view.hovered) {
            (Some(press), _) if press.dragged && turning => CursorStyle::Grabbing,
            (_, Some(_)) => CursorStyle::Hand,
            (_, None) if turning => CursorStyle::Grab,
            _ => CursorStyle::Arrow,
        });
    }
}

/// Asks for one more frame when layout has just moved a slot from the size
/// its picture was made for, or started a label on its way.
fn catch_up(world: &mut World) {
    for entity in views(world) {
        let stale = world.get::<SpaceView>(entity).is_some_and(|view| {
            let size = view.frame.as_ref().map(|f| f.size());
            world.get::<Rect>(view.surface).is_some_and(|r| {
                r.w >= 1.0 && r.h >= 1.0 && (view.fresh || size != Some([r.w, r.h]))
            })
        });
        if stale {
            if let Some(slot) = world.get_mut::<EffectSlot>(entity) {
                slot.animated = true;
            }
        }
    }
}

fn view_of(world: &mut World, surface: Entity) -> Option<&mut SpaceView> {
    let view = world.get::<Parent>(surface)?.entity;
    world.get_mut::<SpaceView>(view)
}

fn on_key(world: &mut World, surface: Entity, event: &KeyEvent) -> bool {
    view_of(world, surface).is_some_and(|view| view.key(event))
}

fn on_access(world: &mut World, surface: Entity, id: u64) -> AccessCommandResult {
    let chosen = items::key_of::<Id>(world, surface, id)
        .and_then(|id| view_of(world, surface).map(|view| view.choose(&id)));
    if chosen == Some(true) {
        AccessCommandResult::Applied
    } else {
        AccessCommandResult::Rejected
    }
}

/// A ring around the keyboard's point while the focus indicator shows.
struct FocusRing {
    view: Entity,
    surface: Entity,
}

impl CanvasPainter for FocusRing {
    fn paint(&self, world: &World, canvas: &mut Canvas) {
        if !rndr_core::focus_ring_visible(world, self.surface) {
            return;
        }
        let (Some(view), Some(rect)) = (
            world.get::<SpaceView>(self.view),
            world.get::<Rect>(self.surface),
        ) else {
            return;
        };
        if view.travel.focus().is_some() {
            return; // The camera itself shows where it is.
        }
        let Some(point) = view
            .frame
            .as_ref()
            .zip(view.cursor.as_ref())
            .and_then(|(frame, id)| frame.point(id).filter(|p| frame.choosable(p)))
        else {
            return;
        };
        let radius = (point.radius + 6.0).min(REACH * 2.0);
        canvas.stroke(
            Path::ellipse(
                [rect.x + point.at[0], rect.y + point.at[1]],
                [radius, radius],
            ),
            rndr_core::theme_of(world).text,
            Stroke::solid(2.0),
        );
    }
}
