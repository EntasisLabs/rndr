//! A surface you pan and zoom: a [`SurfaceSlot`] whose content sits under a
//! [`Camera`] the person moves with the wheel, the primary key and wheel,
//! trackpad pinch and two-finger pan, and that the app can glide.
//!
//! The host owns the camera and a [`PanZoom`] beside it. Each frame it calls
//! [`PanZoom::update`] with the camera and paints with the one it gets back;
//! [`PanZoom::take_wheel`] runs at the front of the Input schedule so the
//! wheel reaches the surface before layout's scroll pass takes it. Presses
//! and the wheel over controls the host laid above the slot belong to those
//! controls, not to the surface; a drag that began on the surface keeps it
//! when it leaves.
//!
//! ```no_run
//! use rndr_paint::pan_zoom::{Camera, PanZoom};
//! # let world = &mut rndr_core::World::new();
//! let mut camera = Camera::default();
//! let mut surface = PanZoom::new(7); // the SurfaceSlot's id
//! // Front of the Input schedule:
//! surface.take_wheel(world);
//! // Each frame:
//! if let Some(frame) = surface.update(world, camera) {
//!     camera = frame.camera;
//!     // ...hit-test frame.pointer, then paint with camera.affine()...
//! }
//! surface.keep_awake(world, false);
//! ```

use crate::Affine;
use rndr_core::{
    hit_test, platform_of, Entity, Input, Parent, Rect, SurfaceSlot, TimerHandle, World,
};

/// Where content appears in a view: view = content × zoom + pan. Points are
/// logical, relative to the surface's top-left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Horizontal offset of the content's origin in the view.
    pub pan_x: f64,
    /// Vertical offset of the content's origin in the view.
    pub pan_y: f64,
    /// View points per content point.
    pub zoom: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
        }
    }
}

impl Camera {
    /// Furthest out [`Self::zoom_at`] goes.
    pub const MIN_ZOOM: f64 = 0.02;
    /// Furthest in [`Self::zoom_at`] goes.
    pub const MAX_ZOOM: f64 = 8.0;

    /// The content point shown at view point `p`.
    pub fn view_to_content(&self, p: [f64; 2]) -> [f64; 2] {
        [
            (p[0] - self.pan_x) / self.zoom,
            (p[1] - self.pan_y) / self.zoom,
        ]
    }

    /// Where content point `p` shows in the view.
    pub fn content_to_view(&self, p: [f64; 2]) -> [f64; 2] {
        [p[0] * self.zoom + self.pan_x, p[1] * self.zoom + self.pan_y]
    }

    /// Zoomed to `zoom`, clamped, keeping the content under `anchor` (a view
    /// point) in place.
    pub fn zoom_at(&self, anchor: [f64; 2], zoom: f64) -> Camera {
        let zoom = zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        let content = self.view_to_content(anchor);
        Camera {
            zoom,
            pan_x: anchor[0] - content[0] * zoom,
            pan_y: anchor[1] - content[1] * zoom,
        }
    }

    /// The content-to-view transform.
    pub fn affine(&self) -> Affine {
        Affine {
            m: [
                self.zoom as f32,
                0.0,
                0.0,
                self.zoom as f32,
                self.pan_x as f32,
                self.pan_y as f32,
            ],
        }
    }

    /// The content shown in a view of `size`, grown by `margin` view points
    /// on every side: `[x, y, width, height]`.
    pub fn visible(&self, size: [f32; 2], margin: f64) -> [f64; 4] {
        let a = self.view_to_content([-margin, -margin]);
        let b = self.view_to_content([f64::from(size[0]) + margin, f64::from(size[1]) + margin]);
        [a[0], a[1], b[0] - a[0], b[1] - a[1]]
    }
}

/// Seconds a [`PanZoom::glide_to`] takes.
pub const GLIDE_SECONDS: f64 = 0.25;

/// The camera `u` (0 to 1) of the way from `from` to `to`: eased in and out,
/// zoom even on a log scale, and the pan blended per unit of zoom, so the move
/// reads as one camera move rather than a slide and a separate zoom.
pub fn glide_at(from: Camera, to: Camera, u: f64) -> Camera {
    // Land exactly on the ends, which the log scale would round.
    if u <= 0.0 {
        return from;
    }
    if u >= 1.0 {
        return to;
    }
    let e = u * u * (3.0 - 2.0 * u);
    let zoom = (from.zoom.ln() + (to.zoom.ln() - from.zoom.ln()) * e).exp();
    let mix = |a: f64, b: f64| a + (b - a) * e;
    Camera {
        pan_x: mix(from.pan_x / from.zoom, to.pan_x / to.zoom) * zoom,
        pan_y: mix(from.pan_y / from.zoom, to.pan_y / to.zoom) * zoom,
        zoom,
    }
}

/// The entity laid out for the [`SurfaceSlot`] with `id`.
pub fn slot_entity(world: &World, id: u64) -> Option<Entity> {
    world
        .entities_with::<SurfaceSlot>()
        .into_iter()
        .find(|e| world.get::<SurfaceSlot>(*e).is_some_and(|s| s.id == id))
}

/// The laid-out rect of the [`SurfaceSlot`] with `id`, in window points.
pub fn slot_rect(world: &World, id: u64) -> Option<Rect> {
    slot_entity(world, id).and_then(|e| world.get::<Rect>(e).copied())
}

/// Something painted above the slot with `id`, such as a floating toolbar the
/// host laid over it, is under `point` (window points). Presses, hover and the
/// wheel there belong to it.
pub fn covered(world: &World, id: u64, point: [f32; 2]) -> bool {
    let Some(slot) = slot_entity(world, id) else {
        return false;
    };
    let Some(mut hit) = hit_test(world, point[0], point[1]) else {
        return false;
    };
    for _ in 0..256 {
        if hit == slot {
            return false;
        }
        match world.get::<Parent>(hit) {
            Some(parent) => hit = parent.entity,
            None => return true,
        }
    }
    true
}

/// A pan-and-zoom surface's input state, owned by the host beside its
/// [`Camera`]. See the [module docs](self).
#[derive(Default)]
pub struct PanZoom {
    /// The [`SurfaceSlot`] id the surface is laid out in.
    pub slot: u64,
    wheel: [f32; 2],
    captured: bool,
    /// From, to, and the start in seconds once the first frame has run.
    glide: Option<(Camera, Camera, Option<f64>)>,
    tick: Option<TimerHandle>,
}

/// Sent by the timer that keeps frames coming while a surface animates.
#[derive(Debug, Clone, Copy)]
struct SurfaceTick;
impl rndr_core::Event for SurfaceTick {}

/// One frame over a surface, from [`PanZoom::update`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The camera to use this frame.
    pub camera: Camera,
    /// The slot's rect in window points.
    pub rect: Rect,
    /// The pointer relative to the slot, while it is over the surface and not
    /// over controls laid above it, or while a press that began on the
    /// surface is held. `None` otherwise.
    pub pointer: Option<[f32; 2]>,
    /// The person panned or zoomed this frame.
    pub moved: bool,
}

impl PanZoom {
    /// A surface for the [`SurfaceSlot`] with id `slot`.
    pub fn new(slot: u64) -> Self {
        Self {
            slot,
            ..Self::default()
        }
    }

    /// Move the camera from `from` to `to` over [`GLIDE_SECONDS`], easing in
    /// and out; zoom changes evenly on a log scale so it never lurches. Any
    /// pan, zoom or press by the person stops it where it is. Under reduced
    /// motion it jumps.
    pub fn glide_to(&mut self, from: Camera, to: Camera) {
        self.glide = Some((from, to, None));
    }

    /// A glide is in progress.
    pub fn gliding(&self) -> bool {
        self.glide.is_some()
    }

    /// A press that began on the surface is held, so the pointer still counts
    /// when it leaves.
    pub fn captured(&self) -> bool {
        self.captured
    }

    /// Hold or release the pointer for a drag the host owns.
    pub fn set_captured(&mut self, captured: bool) {
        self.captured = captured;
    }

    /// Claims the wheel while the pointer is over the surface (or a press
    /// that began there is held), before layout's scroll pass consumes it for
    /// surrounding scroll ports. `rndr_ui` runs [`rndr_core::apply_scroll`]
    /// at the front of [`rndr_core::Schedule::Input`], so run this with
    /// `add_system_front` after the plugins.
    pub fn take_wheel(&mut self, world: &mut World) {
        let Some(rect) = slot_rect(world, self.slot) else {
            return;
        };
        let Some((position, scroll)) = world
            .resource::<Input>()
            .map(|i| (i.pointer.position, i.scroll))
        else {
            return;
        };
        if scroll == [0.0, 0.0] || !(rect.contains(position[0], position[1]) || self.captured) {
            return;
        }
        if !self.captured && covered(world, self.slot, position) {
            return;
        }
        if let Some(input) = world.resource_mut::<Input>() {
            let scroll = std::mem::take(&mut input.scroll);
            self.wheel[0] += scroll[0];
            self.wheel[1] += scroll[1];
        }
    }

    /// Applies this frame's trackpad gestures, glide and wheel to `camera`,
    /// and tracks presses that begin on the surface. The wheel pans; with the
    /// primary key (Command on macOS, Control elsewhere) it zooms about the
    /// pointer. `None` while the slot is not laid out.
    pub fn update(&mut self, world: &mut World, camera: Camera) -> Option<Frame> {
        // A wheel no system claimed yet, over the surface, is the surface's.
        self.take_wheel(world);
        let rect = slot_rect(world, self.slot)?;
        let input = world.resource::<Input>().cloned().unwrap_or_default();
        let position = input.pointer.position;
        let inside = rect.contains(position[0], position[1]);
        let over = inside && !covered(world, self.slot, position);
        let local = [position[0] - rect.x, position[1] - rect.y];
        let pointer = (over || self.captured).then_some(local);
        let gestures: Vec<rndr_core::Gesture> = if over || self.captured {
            rndr_core::events::<rndr_core::Gesture>(world).to_vec()
        } else {
            Vec::new()
        };
        let now = world
            .resource::<rndr_core::Time>()
            .map_or(0.0, |t| t.now.as_secs_f64());
        let reduced = rndr_core::motion::reduced_motion(world);
        let primary = if platform_of(world).primary_is_super() {
            input.super_key
        } else {
            input.ctrl
        };
        let pressed = input.pointer.pressed && over;
        let wheel = std::mem::take(&mut self.wheel);
        let moved = !gestures.is_empty() || wheel != [0.0, 0.0];
        if moved || pressed {
            self.glide = None;
        }
        let mut camera = camera;
        // Pinch zooms about the pointer, or the middle without one.
        let anchor = pointer.map_or([f64::from(rect.w) / 2.0, f64::from(rect.h) / 2.0], |p| {
            [f64::from(p[0]), f64::from(p[1])]
        });
        for g in &gestures {
            if g.pinch.is_finite() && g.pinch > 0.0 && g.pinch != 1.0 {
                camera = camera.zoom_at(anchor, camera.zoom * f64::from(g.pinch));
            }
            camera.pan_x += f64::from(g.pan[0]);
            camera.pan_y += f64::from(g.pan[1]);
        }
        if let Some((from, to, start)) = self.glide {
            let t0 = start.unwrap_or(now);
            let u = if reduced {
                1.0
            } else {
                ((now - t0) / GLIDE_SECONDS).clamp(0.0, 1.0)
            };
            camera = glide_at(from, to, u);
            self.glide = (u < 1.0).then_some((from, to, Some(t0)));
        }
        if wheel != [0.0, 0.0] {
            if primary {
                let factor = (f64::from(wheel[1]) * 0.01).exp();
                camera = camera.zoom_at(anchor, camera.zoom * factor);
            } else {
                camera.pan_x += f64::from(wheel[0]);
                camera.pan_y += f64::from(wheel[1]);
            }
        }
        // A press on the surface holds the pointer until it is released.
        if pressed {
            self.captured = true;
        } else if input.pointer.released || !input.pointer.down {
            self.captured = false;
        }
        Some(Frame {
            camera,
            rect,
            pointer,
            moved,
        })
    }

    /// Keeps frames coming while a glide runs or the host has something else
    /// moving (`animating`). Call once a frame, after [`Self::update`].
    pub fn keep_awake(&mut self, world: &mut World, animating: bool) {
        if (self.glide.is_some() || animating) && rndr_core::has_runtime(world) {
            // Replacing the handle cancels the previous wake.
            self.tick = Some(rndr_core::after(
                world,
                std::time::Duration::from_millis(16),
                SurfaceTick,
            ));
        } else {
            self.tick = None;
        }
    }
}
