//! Runs a [`Graph`] inside an `rndr_core` world on a pan-and-zoom surface:
//! the layout ticks with the frame clock, a node dragged is pinned under the
//! pointer, a drag on empty space pans, hovering or selecting a node brings
//! its neighborhood forward, and a double press activates it.
//!
//! The slot is also a focusable group for the keyboard and assistive
//! technology: each node is a list item, the selected node is the focused
//! one, arrow keys move to the nearest node that way, Home and End to the
//! first and last, Enter or Space (or an assistive Click) activates, and
//! Escape clears the selection.
//!
//! ```no_run
//! use rndr_graph::{view, Graph, GraphView};
//! # let world = &mut rndr_core::World::new();
//! view::install(world, GraphView::new(Graph::default(), 9)); // the SurfaceSlot's id
//! // Front of the Input schedule:
//! view::take_wheel(world);
//! // Each frame:
//! view::update(world);
//! let opened = world.resource_mut::<GraphView>().map(|v| v.take_activated());
//! ```

use crate::layout::ForceLayout;
use crate::model::Graph;
use crate::paint::{paint_graph, Focus, GraphTheme, Highlight};
use crate::scene;
use rndr_core::{CursorStyle, Input, MotionWatch, PointerButton, World};
use rndr_paint::pan_zoom::{self, Camera, PanZoom};
use rndr_paint::{Affine, Canvas, CanvasPainter, CanvasRegistry, FillRule, Path};
use std::collections::{BTreeSet, HashMap};

/// Seconds the rest of the graph takes to fade back behind a focus.
pub const FOCUS_SECONDS: f64 = 0.15;
/// Two presses on one node within this many seconds activate it.
pub const DOUBLE_PRESS_SECONDS: f64 = 0.4;
/// View points a press moves before it counts as a drag.
const DRAG_SLOP: f32 = 3.0;
/// View points around a node that still hit it.
const HIT_SLOP: f64 = 4.0;

#[derive(Debug, Clone)]
enum Drag {
    /// Holding a node: where it was taken relative to its center.
    Node {
        id: String,
        offset: [f64; 2],
        from: [f32; 2],
        moved: bool,
    },
    /// Panning from the last pointer position.
    Pan { last: [f32; 2] },
}

/// A graph, its layout and camera, and what the person is doing with it.
/// Insert it as a resource with [`install`].
pub struct GraphView {
    /// The [`SurfaceSlot`](rndr_core::SurfaceSlot) id it is laid out in.
    pub slot: u64,
    /// The look that is not per node or edge.
    pub theme: GraphTheme,
    /// Where the graph shows.
    pub camera: Camera,
    /// The selected node, which is also the keyboard's. The host may set it.
    pub selected: Option<String>,
    /// What assistive technology calls the graph as a whole.
    pub access_name: String,
    graph: Graph,
    layout: ForceLayout,
    /// The graph changed and the layout has not seen it yet.
    stale: bool,
    pub(crate) size: [f64; 2],
    hovered: Option<String>,
    drag: Option<Drag>,
    last_press: Option<(String, f64)>,
    pub(crate) activated: Vec<String>,
    /// Synthetic accessibility ids by node id, never reused for another node.
    pub(crate) access_ids: HashMap<String, u64>,
    /// The focused node, its neighborhood, and how far the rest has faded.
    focus: Option<(String, BTreeSet<String>)>,
    fade: f32,
    fit: bool,
    steps: f64,
    surface: PanZoom,
}

impl GraphView {
    /// `graph`, shown in the slot with id `slot`. It fits itself to the
    /// slot once the layout first settles.
    pub fn new(graph: Graph, slot: u64) -> Self {
        Self {
            slot,
            theme: GraphTheme::default(),
            camera: Camera::default(),
            selected: None,
            access_name: "Graph".into(),
            graph,
            layout: ForceLayout::new(),
            stale: true,
            size: [0.0, 0.0],
            hovered: None,
            drag: None,
            last_press: None,
            activated: Vec::new(),
            access_ids: HashMap::new(),
            focus: None,
            fade: 0.0,
            fit: true,
            steps: 0.0,
            surface: PanZoom::new(slot),
        }
    }

    /// The graph shown.
    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    /// Shows `graph` instead. Nodes still present keep their place; new ones
    /// start at their seed or on a ring, and the layout wakes.
    pub fn set_graph(&mut self, graph: Graph) {
        self.graph = graph;
        self.stale = true;
        let keep =
            |id: &Option<String>, g: &Graph| id.as_deref().is_some_and(|i| g.node(i).is_some());
        if !keep(&self.selected, &self.graph) {
            self.selected = None;
        }
        if !keep(&self.hovered, &self.graph) {
            self.hovered = None;
        }
    }

    /// The layout, for reading positions or changing its settings.
    pub fn layout(&self) -> &ForceLayout {
        &self.layout
    }

    /// The layout, to pin a node or restart it.
    pub fn layout_mut(&mut self) -> &mut ForceLayout {
        &mut self.layout
    }

    /// The node under the pointer.
    pub fn hovered(&self) -> Option<&str> {
        self.hovered.as_deref()
    }

    /// Nodes double-pressed since the last call, oldest first.
    pub fn take_activated(&mut self) -> Vec<String> {
        std::mem::take(&mut self.activated)
    }

    /// Glides the camera to show the whole graph on the next frame.
    pub fn fit(&mut self) {
        self.fit = true;
    }

    /// Glides the camera to center node `id`, keeping the zoom.
    pub fn reveal(&mut self, id: &str) {
        let Some([x, y]) = self.layout.position(id) else {
            return;
        };
        let c = self.camera;
        let to = Camera {
            pan_x: self.size[0] / 2.0 - x * c.zoom,
            pan_y: self.size[1] / 2.0 - y * c.zoom,
            zoom: c.zoom,
        };
        self.surface.glide_to(c, to);
    }

    /// Glides to node `id` when it is outside the slot or near its edge.
    pub(crate) fn reveal_if_hidden(&mut self, id: &str) {
        let Some(p) = self.layout.position(id) else {
            return;
        };
        let [x, y] = self.camera.content_to_view(p);
        let margin = 48.0;
        let inside = (margin..=self.size[0] - margin).contains(&x)
            && (margin..=self.size[1] - margin).contains(&y);
        if !inside {
            self.reveal(id);
        }
    }

    /// The camera that shows every node in the slot with a margin, no
    /// closer than 1.6×.
    fn fitted(&self) -> Option<Camera> {
        let [x, y, w, h] = scene::bounds(&self.graph, &self.layout)?;
        let [sw, sh] = self.size;
        if sw <= 0.0 || sh <= 0.0 {
            return None;
        }
        let margin = 48.0;
        let zoom = ((sw - margin * 2.0) / w.max(1.0))
            .min((sh - margin * 2.0) / h.max(1.0))
            .clamp(Camera::MIN_ZOOM, 1.6);
        Some(Camera {
            pan_x: sw / 2.0 - (x + w / 2.0) * zoom,
            pan_y: sh / 2.0 - (y + h / 2.0) * zoom,
            zoom,
        })
    }

    /// The node the fade is about now: hovered first, then selected.
    fn wanted_focus(&self) -> Option<&str> {
        self.hovered.as_deref().or(self.selected.as_deref())
    }
}

/// Inserts `view` and registers its painter for `view.slot`. Spawn a
/// [`SurfaceSlot`](rndr_core::SurfaceSlot) with that id where the graph
/// belongs, run [`take_wheel`] at the front of the Input schedule and
/// [`update`] each frame.
pub fn install(world: &mut World, view: GraphView) {
    let slot = view.slot;
    world.insert_resource(view);
    if world.resource::<CanvasRegistry>().is_none() {
        world.insert_resource(CanvasRegistry::new());
    }
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        registry.insert(slot, GraphPainter);
    }
    world.insert_resource(MotionWatch { active: true });
}

/// Claims the wheel over the graph before layout's scroll pass takes it; see
/// [`PanZoom::take_wheel`].
pub fn take_wheel(world: &mut World) {
    with_surface(world, |surface, world| surface.take_wheel(world));
}

fn with_surface<T>(world: &mut World, f: impl FnOnce(&mut PanZoom, &mut World) -> T) -> Option<T> {
    let mut surface = std::mem::take(&mut world.resource_mut::<GraphView>()?.surface);
    let out = f(&mut surface, world);
    if let Some(view) = world.resource_mut::<GraphView>() {
        view.surface = surface;
    }
    Some(out)
}

/// Feeds this frame's input and clock to the installed [`GraphView`].
pub fn update(world: &mut World) {
    let Some(camera) = world.resource::<GraphView>().map(|v| v.camera) else {
        return;
    };
    let Some(frame) = with_surface(world, |surface, world| surface.update(world, camera)).flatten()
    else {
        return;
    };
    let input = world.resource::<Input>().cloned().unwrap_or_default();
    let (now, delta) = world
        .resource::<rndr_core::Time>()
        .map_or((0.0, 1.0 / 60.0), |t| {
            (t.now.as_secs_f64(), t.delta.as_secs_f64())
        });
    let reduced = rndr_core::motion::reduced_motion(world);
    let Some(view) = world.resource_mut::<GraphView>() else {
        return;
    };
    view.camera = frame.camera;
    view.size = [f64::from(frame.rect.w), f64::from(frame.rect.h)];
    if view.stale {
        view.stale = false;
        let (nodes, links) = (view.graph.layout_nodes(), view.graph.layout_links());
        view.layout.set_graph(&nodes, &links, view.size);
    }

    pointer(view, &input, frame.pointer, now);

    // The layout runs at about 60 steps a second whatever the frame rate
    // (every other frame at 120 Hz), catching up at most four steps a frame.
    let mut awake = !view.layout.sleeping();
    if awake {
        view.steps = (view.steps + delta.clamp(0.0, 0.25) * 60.0).min(4.0);
        // A hair under one, so a 60 Hz frame's rounding still steps.
        while view.steps >= 1.0 - 1e-6 && awake {
            // Never below zero, or the hair would add up over many steps.
            view.steps = (view.steps - 1.0).max(0.0);
            awake = view.layout.tick();
        }
    } else {
        view.steps = 0.0;
    }
    if view.fit && !awake && view.drag.is_none() {
        view.fit = false;
        if let Some(to) = view.fitted() {
            view.surface.glide_to(view.camera, to);
        }
    }

    // Bring the hovered or selected node's neighborhood forward.
    let wanted = view.wanted_focus().map(str::to_owned);
    let step = if reduced {
        1.0
    } else {
        (delta / FOCUS_SECONDS) as f32
    };
    match wanted {
        Some(id) => {
            if view.focus.as_ref().is_none_or(|(f, _)| *f != id) {
                let kept = view.graph.neighborhood(&id);
                view.focus = Some((id, kept));
            }
            view.fade = (view.fade + step).min(1.0);
        }
        None => {
            view.fade = (view.fade - step).max(0.0);
            if view.fade == 0.0 {
                view.focus = None;
            }
        }
    }
    let fading = view.focus.is_some() && view.fade > 0.0 && view.fade < 1.0;
    let animating = awake || fading || view.drag.is_some();
    let cursor = match (&view.drag, &view.hovered) {
        (Some(Drag::Node { .. }), _) | (Some(Drag::Pan { .. }), _) => Some(CursorStyle::Grabbing),
        (None, Some(_)) => Some(CursorStyle::Grab),
        (None, None) => frame.pointer.map(|_| CursorStyle::Arrow),
    };
    with_surface(world, |surface, world| surface.keep_awake(world, animating));
    if let Some(cursor) = cursor {
        world.insert_resource(cursor);
    }
    crate::access::publish(world);
}

/// Presses, drags, hover and double presses.
fn pointer(view: &mut GraphView, input: &Input, at: Option<[f32; 2]>, now: f64) {
    let p = &input.pointer;
    let primary = p.button == PointerButton::Left;
    let camera = view.camera;
    let content = |v: [f32; 2]| camera.view_to_content([f64::from(v[0]), f64::from(v[1])]);
    if let Some(at) = at.filter(|_| p.pressed && primary) {
        let point = content(at);
        let hit = scene::hit(&view.graph, &view.layout, point, HIT_SLOP / camera.zoom)
            .map(|n| n.id.clone());
        match hit {
            Some(id) => {
                let [x, y] = view.layout.position(&id).unwrap_or(point);
                let double = view
                    .last_press
                    .as_ref()
                    .is_some_and(|(last, t)| *last == id && now - t <= DOUBLE_PRESS_SECONDS);
                if double {
                    view.activated.push(id.clone());
                    view.last_press = None;
                } else {
                    view.last_press = Some((id.clone(), now));
                }
                view.selected = Some(id.clone());
                view.drag = Some(Drag::Node {
                    id,
                    offset: [x - point[0], y - point[1]],
                    from: at,
                    moved: false,
                });
            }
            None => {
                view.selected = None;
                view.last_press = None;
                view.drag = Some(Drag::Pan { last: at });
            }
        }
        view.surface.set_captured(true);
    }
    if let (Some(at), true) = (at, p.down) {
        match &mut view.drag {
            Some(Drag::Node {
                id,
                offset,
                from,
                moved,
            }) => {
                if !*moved && (at[0] - from[0]).hypot(at[1] - from[1]) >= DRAG_SLOP {
                    *moved = true;
                }
                if *moved {
                    let point = content(at);
                    let id = id.clone();
                    let to = [point[0] + offset[0], point[1] + offset[1]];
                    view.layout.pin(&id, to);
                }
            }
            Some(Drag::Pan { last }) => {
                view.camera.pan_x += f64::from(at[0] - last[0]);
                view.camera.pan_y += f64::from(at[1] - last[1]);
                *last = at;
            }
            None => {}
        }
    }
    if p.released || !p.down {
        if let Some(Drag::Node { id, .. }) = view.drag.take() {
            view.layout.unpin(&id);
        }
        view.drag = None;
        view.surface.set_captured(false);
    }
    view.hovered = match &view.drag {
        Some(Drag::Node { id, .. }) => Some(id.clone()),
        Some(Drag::Pan { .. }) => None,
        None => at.and_then(|at| {
            scene::hit(
                &view.graph,
                &view.layout,
                content(at),
                HIT_SLOP / camera.zoom,
            )
            .map(|n| n.id.clone())
        }),
    };
}

struct GraphPainter;

impl CanvasPainter for GraphPainter {
    fn paint(&self, world: &World, canvas: &mut Canvas) {
        let Some(view) = world.resource::<GraphView>() else {
            return;
        };
        let Some(rect) = pan_zoom::slot_rect(world, view.slot) else {
            return;
        };
        let camera = view.camera;
        // The keyboard's node, while the graph shows its focus ring.
        let keyboard = view.selected.as_deref().filter(|_| {
            pan_zoom::slot_entity(world, view.slot)
                .is_some_and(|e| rndr_core::focus_ring_visible(world, e))
        });
        canvas.set_camera(camera.affine().then(Affine::translate(rect.x, rect.y)));
        if view.theme.backdrop.a > 0.0 {
            let [x, y, w, h] = camera.visible([rect.w, rect.h], 0.0);
            let corners =
                [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|[a, b]| [a as f32, b as f32]);
            canvas.fill(
                Path::polygon(&corners),
                view.theme.backdrop,
                FillRule::NonZero,
            );
        }
        let focus = view.focus.as_ref().map(|(center, kept)| Focus {
            center,
            kept,
            amount: view.fade,
        });
        paint_graph(
            canvas,
            world,
            &view.graph,
            &view.layout,
            &view.theme,
            Highlight {
                hovered: view.hovered.as_deref(),
                selected: view.selected.as_deref(),
                keyboard,
                focus,
            },
            camera.zoom,
            Some(camera.visible([rect.w, rect.h], 64.0)),
        );
    }
}
