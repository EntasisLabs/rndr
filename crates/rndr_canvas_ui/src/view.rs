//! Runs a [`CanvasEditor`] inside an `rndr_core` world: reads pointer, pen,
//! wheel and key input over a [`SurfaceSlot`], and paints the scene and
//! overlay into that slot.

use crate::editor::{
    self, CanvasEditor, CursorHint, EditorInput, Key, Modifiers, PointerInput, Sample,
};
use crate::overlay::{paint_overlay, OverlayTheme};
use crate::paint::{affine, paint_nodes, EngineMeasure, ImageIds};
use rndr_canvas::text::{EstimateMeasure, TextMeasure};
use rndr_canvas::{Camera, Vec2};
use rndr_core::{
    hit_test, platform_of, Color, CursorStyle, Entity, Input, LogicalKey, MotionWatch, NamedKey,
    Parent, PointerButton, PointerKind as CoreKind, Pointers, Rect, SurfaceSlot, World,
};
use rndr_paint::{Canvas, CanvasPainter, CanvasRegistry, FillRule, Path};

/// The editor and what painting it needs. Insert it as a resource with
/// [`install`].
pub struct CanvasView {
    pub editor: CanvasEditor,
    /// Texture ids for the document's image assets.
    pub images: ImageIds,
    pub overlay: OverlayTheme,
    /// Painted under the scene across the whole slot, so a transparent scene
    /// background still reads as a canvas. Transparent shows the window.
    pub backdrop: Color,
    /// The [`SurfaceSlot`] id the canvas is laid out in.
    pub slot: u64,
    /// Draw a dot grid under the scene that stays even as the camera zooms.
    pub grid: bool,
    /// Show an overview of the whole board in the bottom-right corner
    /// (see [`crate::minimap`]); pressing or dragging on it moves the view.
    pub minimap: bool,
    /// A press on the minimap is held, with the map as it was at the
    /// press: moving the view changes what the map shows, so a drag reads
    /// the pointer against the map it started on.
    on_map: Option<crate::minimap::Projection>,
    /// The minimap's content for an editor generation, drawn again until
    /// the document or what the map shows changes.
    map_cache: std::sync::Mutex<Option<MapCache>>,
    captured: bool,
    wheel: [f32; 2],
    /// A camera move in progress: from, to, and its start in seconds.
    glide: Option<(Camera, Camera, Option<f64>)>,
    /// Wakes the next frame while something on the canvas animates without
    /// input: a camera glide or a fading laser trail.
    tick: Option<rndr_core::TimerHandle>,
}

/// What the minimap needs from the board, for one editor generation.
struct MapCache {
    generation: u64,
    content: Option<rndr_canvas::Rect>,
    silhouette: Option<crate::minimap::Silhouette>,
}

/// Sent by the timer that keeps frames coming while the canvas animates.
#[derive(Debug, Clone, Copy)]
struct CanvasTick;
impl rndr_core::Event for CanvasTick {}

impl CanvasView {
    pub fn new(editor: CanvasEditor, slot: u64) -> Self {
        Self {
            editor,
            images: ImageIds::new(),
            overlay: OverlayTheme::default(),
            backdrop: rndr_ui::UiTheme::default().color(rndr_ui::Token::Canvas),
            slot,
            grid: false,
            minimap: false,
            on_map: None,
            map_cache: std::sync::Mutex::new(None),
            captured: false,
            wheel: [0.0, 0.0],
            glide: None,
            tick: None,
        }
    }

    /// Move the camera to `to` over a quarter second, easing in and out;
    /// zoom changes evenly on a log scale so it never lurches. Any pan,
    /// zoom or press by the user stops it where it is. Under reduced
    /// motion it jumps.
    pub fn glide_to(&mut self, to: Camera) {
        self.glide = Some((self.editor.camera, to, None));
    }

    /// A camera move is in progress.
    pub fn gliding(&self) -> bool {
        self.glide.is_some()
    }
}

/// Seconds a [`CanvasView::glide_to`] takes.
const GLIDE: f64 = 0.25;

fn glide_at(from: Camera, to: Camera, u: f64) -> Camera {
    // Ease in and out; interpolate zoom in log space and keep the view
    // centre's path straight by interpolating what the camera shows.
    let e = u * u * (3.0 - 2.0 * u);
    let zoom = (from.zoom.ln() + (to.zoom.ln() - from.zoom.ln()) * e).exp();
    let mix = |a: f64, b: f64| a + (b - a) * e;
    // Pan scales with zoom; blend pan per unit zoom so the motion reads as
    // one camera move rather than a slide plus a separate zoom.
    let px = mix(from.pan_x / from.zoom, to.pan_x / to.zoom) * zoom;
    let py = mix(from.pan_y / from.zoom, to.pan_y / to.zoom) * zoom;
    Camera {
        pan_x: px,
        pan_y: py,
        zoom,
    }
}

/// Inserts `view` and registers its painter for `view.slot`. Spawn a
/// [`SurfaceSlot`] with that id where the canvas belongs, run
/// [`take_wheel`] at the front of the Input schedule and [`update`] each
/// frame.
pub fn install(world: &mut World, view: CanvasView) {
    let slot = view.slot;
    world.insert_resource(view);
    if world.resource::<CanvasRegistry>().is_none() {
        world.insert_resource(CanvasRegistry::new());
    }
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        registry.insert(slot, ViewPainter);
    }
    world.insert_resource(MotionWatch { active: true });
}

fn measure(world: &World) -> Box<dyn TextMeasure> {
    match EngineMeasure::from_world(world) {
        Some(m) => Box::new(m),
        None => Box::new(EstimateMeasure),
    }
}

pub(crate) fn slot_rect(world: &World, slot: u64) -> Option<Rect> {
    slot_entity(world, slot).and_then(|e| world.get::<Rect>(e).copied())
}

fn slot_entity(world: &World, slot: u64) -> Option<Entity> {
    world
        .entities_with::<SurfaceSlot>()
        .into_iter()
        .find(|e| world.get::<SurfaceSlot>(*e).is_some_and(|s| s.id == slot))
}

/// Something painted above the slot, such as a floating toolbar the host
/// laid over the canvas, is under `point`. Presses, hover and the wheel
/// there belong to it, not to the canvas.
fn covered(world: &World, slot: u64, point: [f32; 2]) -> bool {
    let Some(slot) = slot_entity(world, slot) else {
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

fn key(logical: &LogicalKey) -> Option<Key> {
    Some(match logical {
        LogicalKey::Named(NamedKey::Escape) => Key::Escape,
        LogicalKey::Named(NamedKey::Enter) => Key::Enter,
        LogicalKey::Named(NamedKey::Backspace) => Key::Backspace,
        LogicalKey::Named(NamedKey::Delete) => Key::Delete,
        LogicalKey::Named(NamedKey::ArrowLeft) => Key::Left,
        LogicalKey::Named(NamedKey::ArrowRight) => Key::Right,
        LogicalKey::Named(NamedKey::ArrowUp) => Key::Up,
        LogicalKey::Named(NamedKey::ArrowDown) => Key::Down,
        LogicalKey::Character(c) => Key::Char(c.to_ascii_lowercase()),
        _ => return None,
    })
}

/// Builds this frame's [`EditorInput`] from the world. The pointer counts
/// while it is over `rect` or while a press that began there is held.
pub fn editor_input(world: &World, rect: Rect, captured: bool) -> EditorInput {
    let input = world.resource::<Input>().cloned().unwrap_or_default();
    let platform = platform_of(world);
    let origin = [rect.x, rect.y];
    let local = |p: [f32; 2]| [p[0] - origin[0], p[1] - origin[1]];
    let inside = |p: [f32; 2]| {
        p[0] >= rect.x && p[1] >= rect.y && p[0] < rect.x + rect.w && p[1] < rect.y + rect.h
    };
    let pen = world.resource::<Pointers>().and_then(|pointers| {
        pointers
            .iter()
            .find(|c| matches!(c.kind, CoreKind::Pen | CoreKind::Eraser) && (c.down || c.released))
            .cloned()
    });
    let pointer = match pen {
        Some(contact) => Some(PointerInput {
            position: local(contact.position),
            pressed: contact.pressed,
            down: contact.down,
            released: contact.released,
            button: editor::Button::Primary,
            kind: if contact.kind == CoreKind::Eraser {
                editor::PointerKind::Eraser
            } else {
                editor::PointerKind::Pen
            },
            samples: contact
                .samples
                .iter()
                .map(|s| Sample {
                    position: local(s.position),
                    pressure: s.pressure,
                    tilt: s.tilt,
                    time_ms: s.time.as_secs_f64() * 1000.0,
                })
                .collect(),
        }),
        None => {
            let p = input.pointer;
            let touch = world
                .resource::<Pointers>()
                .and_then(|ps| ps.get(p.id).map(|c| c.kind == CoreKind::Touch))
                .unwrap_or(false);
            let samples = world
                .resource::<Pointers>()
                .and_then(|ps| ps.get(p.id))
                .map(|c| {
                    c.samples
                        .iter()
                        .map(|s| Sample {
                            position: local(s.position),
                            pressure: s.pressure,
                            tilt: s.tilt,
                            time_ms: s.time.as_secs_f64() * 1000.0,
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(PointerInput {
                position: local(p.position),
                pressed: p.pressed,
                down: p.down,
                released: p.released,
                button: match p.button {
                    PointerButton::Middle => editor::Button::Middle,
                    PointerButton::Right => editor::Button::Secondary,
                    _ => editor::Button::Primary,
                },
                kind: if touch {
                    editor::PointerKind::Touch
                } else {
                    editor::PointerKind::Mouse
                },
                samples,
            })
        }
    };
    let pointer = pointer.filter(|p| {
        let window = [p.position[0] + origin[0], p.position[1] + origin[1]];
        if p.pressed {
            inside(window)
        } else {
            captured || inside(window)
        }
    });
    let over = pointer.is_some();
    let modifiers = Modifiers {
        shift: input.shift,
        alt: input.alt,
        primary: if platform.primary_is_super() {
            input.super_key
        } else {
            input.ctrl
        },
    };
    EditorInput {
        pointer,
        scroll: if over { input.scroll } else { [0.0, 0.0] },
        modifiers,
        keys: input
            .keys
            .iter()
            .filter(|e| !e.released)
            .filter_map(|e| {
                key(&e.logical).map(|k| {
                    (
                        k,
                        Modifiers {
                            shift: e.modifiers.shift,
                            alt: e.modifiers.alt,
                            primary: e.modifiers.primary(platform),
                        },
                    )
                })
            })
            .collect(),
        text: if modifiers.primary {
            String::new()
        } else {
            input.chars.clone()
        },
        viewport: [rect.w, rect.h],
        // The frame clock, so idle frames still age the laser trail.
        time_ms: world
            .resource::<rndr_core::Time>()
            .map(|t| t.now.as_secs_f64() * 1000.0)
            .or_else(|| {
                world
                    .resource::<Pointers>()
                    .and_then(|ps| ps.primary().map(|c| c.time.as_secs_f64() * 1000.0))
            })
            .unwrap_or(0.0),
    }
}

/// Claims the wheel while the pointer is over the canvas (or a press that
/// began there is held), before layout's scroll pass consumes it for the
/// surrounding scrollports. `rndr_ui` runs [`rndr_core::apply_scroll`] at the
/// front of [`rndr_core::Schedule::Input`], so add this with
/// `add_system_front` after the plugins. The next [`update`] pans or zooms
/// with it.
pub fn take_wheel(world: &mut World) {
    let Some((slot, captured)) = world.resource::<CanvasView>().map(|v| (v.slot, v.captured))
    else {
        return;
    };
    let Some(rect) = slot_rect(world, slot) else {
        return;
    };
    let Some((position, scroll)) = world
        .resource::<Input>()
        .map(|i| (i.pointer.position, i.scroll))
    else {
        return;
    };
    let [x, y] = position;
    let inside = x >= rect.x && y >= rect.y && x < rect.x + rect.w && y < rect.y + rect.h;
    if scroll == [0.0, 0.0] || !(inside || captured) {
        return;
    }
    if !captured && covered(world, slot, [x, y]) {
        return;
    }
    let Some(input) = world.resource_mut::<Input>() else {
        return;
    };
    let scroll = std::mem::take(&mut input.scroll);
    if let Some(view) = world.resource_mut::<CanvasView>() {
        view.wheel[0] += scroll[0];
        view.wheel[1] += scroll[1];
    }
}

/// What a clipboard shortcut asks the canvas to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardEdit {
    Copy,
    Cut,
    Paste,
}

/// A text field or prompt has keyboard focus, so clipboard shortcuts are
/// its own.
fn text_focused(world: &World) -> bool {
    world
        .resource::<rndr_core::Focus>()
        .and_then(|f| f.entity)
        .is_some_and(|e| world.has::<rndr_core::TextField>(e) || world.has::<rndr_core::Prompt>(e))
}

/// Copy, cut or paste on the installed [`CanvasView`] through the app's
/// [`rndr_core::Clipboard`], which the desktop runner keeps in step with
/// the system clipboard. Copied nodes are written as tagged JSON text (see
/// [`rndr_canvas::clipboard`]); pasting other text adds a text node.
/// Returns whether anything changed.
pub fn clipboard(world: &mut World, edit: ClipboardEdit) -> bool {
    let viewport = world
        .resource::<CanvasView>()
        .and_then(|v| slot_rect(world, v.slot))
        .map_or([800.0, 600.0], |r| [r.w, r.h]);
    let pasted = world
        .resource::<rndr_core::Clipboard>()
        .map(|c| c.text.clone())
        .unwrap_or_default();
    let measure = measure(world);
    let Some(view) = world.resource_mut::<CanvasView>() else {
        return false;
    };
    let copied = match edit {
        ClipboardEdit::Copy => view.editor.copy(),
        ClipboardEdit::Cut => view.editor.cut(),
        ClipboardEdit::Paste => {
            return view.editor.paste(&pasted, viewport, measure.as_ref());
        }
    };
    let Some(text) = copied else {
        return false;
    };
    if world.resource::<rndr_core::Clipboard>().is_none() {
        world.insert_resource(rndr_core::Clipboard::default());
    }
    if let Some(clipboard) = world.resource_mut::<rndr_core::Clipboard>() {
        clipboard.html.clear();
        clipboard.html_text = text.clone();
        clipboard.text = text;
        clipboard.dirty = true;
    }
    edit == ClipboardEdit::Cut
}

/// Feeds this frame's input to the installed [`CanvasView`].
pub fn update(world: &mut World) {
    let Some(slot) = world.resource::<CanvasView>().map(|v| v.slot) else {
        return;
    };
    let Some(rect) = slot_rect(world, slot) else {
        return;
    };
    let captured = world.resource::<CanvasView>().is_some_and(|v| v.captured);
    let mut input = editor_input(world, rect, captured);
    // Clipboard shortcuts, unless a text field has them.
    if !text_focused(world) {
        let edits: Vec<ClipboardEdit> = input
            .keys
            .iter()
            .filter(|(_, m)| m.primary && !m.alt)
            .filter_map(|(k, _)| match k {
                Key::Char('c') => Some(ClipboardEdit::Copy),
                Key::Char('x') => Some(ClipboardEdit::Cut),
                Key::Char('v') => Some(ClipboardEdit::Paste),
                _ => None,
            })
            .collect();
        for edit in edits {
            clipboard(world, edit);
        }
    }
    // A press or hover over controls laid above the canvas is theirs. A drag
    // that began on the canvas keeps going under them.
    if !captured
        && world
            .resource::<Input>()
            .is_some_and(|i| covered(world, slot, i.pointer.position))
    {
        input.pointer = None;
        input.scroll = [0.0, 0.0];
    }
    // Trackpad and touch gestures over the canvas: pinch zooms about the
    // pointer, a two-finger pan moves the camera.
    let pointer = world.resource::<Input>().map(|i| i.pointer.position);
    let over = pointer.is_some_and(|p| rect.contains(p[0], p[1]) && !covered(world, slot, p));
    let gestures: Vec<rndr_core::Gesture> = if over || captured {
        rndr_core::events::<rndr_core::Gesture>(world).to_vec()
    } else {
        Vec::new()
    };
    let now = world
        .resource::<rndr_core::Time>()
        .map_or(0.0, |t| t.now.as_secs_f64());
    let reduced = rndr_core::motion::reduced_motion(world);
    let measure = measure(world);
    let Some(view) = world.resource_mut::<CanvasView>() else {
        return;
    };
    let anchor = pointer.map_or(
        Vec2::new(f64::from(rect.w) / 2.0, f64::from(rect.h) / 2.0),
        |p| Vec2::new(f64::from(p[0] - rect.x), f64::from(p[1] - rect.y)),
    );
    let user_moved = !gestures.is_empty()
        || input.scroll != [0.0, 0.0]
        || view.wheel != [0.0, 0.0]
        || input.pointer.as_ref().is_some_and(|p| p.pressed);
    if user_moved {
        view.glide = None;
    }
    for g in &gestures {
        let mut camera = view.editor.camera;
        if g.pinch.is_finite() && g.pinch > 0.0 && g.pinch != 1.0 {
            camera = camera.zoom_at(anchor, camera.zoom * f64::from(g.pinch));
        }
        camera.pan_x += f64::from(g.pan[0]);
        camera.pan_y += f64::from(g.pan[1]);
        view.editor.camera = camera;
    }
    if let Some((from, to, start)) = view.glide {
        let t0 = start.unwrap_or(now);
        let u = if reduced {
            1.0
        } else {
            ((now - t0) / GLIDE).clamp(0.0, 1.0)
        };
        view.editor.camera = glide_at(from, to, u);
        view.glide = (u < 1.0).then_some((from, to, Some(t0)));
    }
    let wheel = std::mem::take(&mut view.wheel);
    input.scroll[0] += wheel[0];
    input.scroll[1] += wheel[1];
    // A press on the minimap, and its drag, move the view there and are
    // not the editor's.
    if view.minimap {
        let size = [rect.w, rect.h];
        if let Some(p) = &input.pointer {
            let map = crate::minimap::placement(size);
            if p.pressed && map.is_some_and(|m| m.contains(p.position[0], p.position[1])) {
                let shown = view.editor.shown_nodes();
                let projection = crate::minimap::projection(&shown, view.editor.camera, size);
                drop(shown);
                view.on_map = projection;
                view.glide = None;
            }
            if let Some(projection) = view.on_map {
                let target = projection.to_scene(p.position);
                let camera = view.editor.camera;
                let centre = camera.scene_to_view(target);
                view.editor.camera = Camera {
                    pan_x: camera.pan_x + f64::from(size[0]) / 2.0 - centre.x,
                    pan_y: camera.pan_y + f64::from(size[1]) / 2.0 - centre.y,
                    ..camera
                };
                if p.released || !p.down {
                    view.on_map = None;
                }
                // Keep the drag when it leaves the map or the canvas.
                view.captured = view.on_map.is_some();
                input.pointer = None;
                input.scroll = [0.0, 0.0];
            } else if map.is_some_and(|m| m.contains(p.position[0], p.position[1])) && !p.down {
                // Hovering the map is not hovering the board.
                input.pointer = None;
            }
        }
    }
    let response = view.editor.handle(&input, measure.as_ref());
    if let Some(p) = &input.pointer {
        view.captured = p.down && !p.released;
    }
    // Keep frames coming while the camera glides or the laser fades;
    // replacing the handle cancels the previous wake.
    let animating = view.glide.is_some() || view.editor.animating();
    let has_tick = view.tick.is_some();
    if animating && rndr_core::has_runtime(world) {
        let handle = rndr_core::after(world, std::time::Duration::from_millis(16), CanvasTick);
        if let Some(view) = world.resource_mut::<CanvasView>() {
            view.tick = Some(handle);
        }
    } else if has_tick {
        if let Some(view) = world.resource_mut::<CanvasView>() {
            view.tick = None;
        }
    }
    if input.pointer.is_some() {
        world.insert_resource(match response.cursor {
            CursorHint::Text => CursorStyle::Text,
            CursorHint::Grab => CursorStyle::Grab,
            CursorHint::Move => CursorStyle::Move,
            CursorHint::Crosshair => CursorStyle::Crosshair,
            CursorHint::Default => CursorStyle::Arrow,
        });
    }
}

struct ViewPainter;

impl CanvasPainter for ViewPainter {
    fn paint(&self, world: &World, canvas: &mut Canvas) {
        let Some(view) = world.resource::<CanvasView>() else {
            return;
        };
        let measure = measure(world);
        // Surfaces paint in window coordinates; the editor works relative
        // to the slot.
        let Some(rect) = slot_rect(world, view.slot) else {
            return;
        };
        let to_window = rndr_canvas::Matrix::translate(f64::from(rect.x), f64::from(rect.y));
        let camera = view.editor.camera;
        canvas.set_camera(affine(to_window.then(camera.matrix())));
        if view.backdrop.a > 0.0 {
            let corner = |x: f32, y: f32| {
                let p = camera.view_to_scene(Vec2::new(f64::from(x), f64::from(y)));
                [p.x as f32, p.y as f32]
            };
            canvas.fill(
                Path::polygon(&[
                    corner(0.0, 0.0),
                    corner(rect.w, 0.0),
                    corner(rect.w, rect.h),
                    corner(0.0, rect.h),
                ]),
                view.backdrop,
                FillRule::NonZero,
            );
        }
        if view.grid {
            paint_grid(canvas, camera, rect, view.overlay.grid);
        }
        // Only what is on screen, give or take a margin.
        let margin = 64.0;
        let top_left = camera.view_to_scene(Vec2::new(-margin, -margin));
        let bottom_right = camera.view_to_scene(Vec2::new(
            f64::from(rect.w) + margin,
            f64::from(rect.h) + margin,
        ));
        let visible = rndr_canvas::Rect::new(
            top_left.x,
            top_left.y,
            bottom_right.x - top_left.x,
            bottom_right.y - top_left.y,
        );
        paint_nodes(
            canvas,
            world,
            view.editor.background(),
            &view.editor.shown_nodes(),
            &view.images,
            measure.as_ref(),
            Some(visible),
        );
        paint_overlay(canvas, &view.editor, measure.as_ref(), &view.overlay);
        crate::overlay::paint_peers(canvas, world, &view.editor, measure.as_ref());
        if view.minimap {
            let size = [rect.w, rect.h];
            let shown = view.editor.shown_nodes();
            // While the saved document shows, its content bounds and map
            // content are reused until it changes; a draft changes every
            // frame anyway.
            let generation =
                matches!(shown, std::borrow::Cow::Borrowed(_)).then(|| view.editor.generation());
            let mut cache = view
                .map_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let current = cache.as_mut().filter(|c| Some(c.generation) == generation);
            let content = match &current {
                Some(c) => c.content,
                None => crate::minimap::content(&shown),
            };
            if let Some(projection) = crate::minimap::projection_of(content, camera, size) {
                let theme = view.overlay.minimap;
                // Back to the canvas's own points for the map.
                canvas.push_transform(affine(camera.matrix().inverse()));
                match current.and_then(|c| c.silhouette.as_ref().filter(|s| s.fits(&projection))) {
                    Some(silhouette) => {
                        crate::minimap::paint_silhouette(canvas, silhouette, &projection, theme);
                    }
                    None => {
                        let silhouette = crate::minimap::Silhouette::new(&shown, &projection);
                        crate::minimap::paint_silhouette(canvas, &silhouette, &projection, theme);
                        if let Some(generation) = generation {
                            *cache = Some(MapCache {
                                generation,
                                content,
                                silhouette: Some(silhouette),
                            });
                        }
                    }
                }
                let marks: Vec<(Vec2, Color)> = view
                    .editor
                    .peers_here()
                    .filter_map(|p| Some((p.pointer?, crate::paint::parse_color(&p.color))))
                    .collect();
                crate::minimap::paint_marks(canvas, &projection, &marks);
                canvas.pop_transform();
            }
        }
    }
}

/// Dots every 20 scene points, or a multiple of that so they stay at least
/// 12 points apart on screen, across the visible part of the slot.
fn paint_grid(canvas: &mut Canvas, camera: Camera, rect: Rect, color: Color) {
    if color.a <= 0.0 || !camera.zoom.is_finite() || camera.zoom <= 0.0 {
        return;
    }
    let mut step = 20.0;
    while step * camera.zoom < 12.0 {
        step *= 2.0;
    }
    let a = camera.view_to_scene(Vec2::new(0.0, 0.0));
    let b = camera.view_to_scene(Vec2::new(f64::from(rect.w), f64::from(rect.h)));
    let (x0, x1) = ((a.x / step).floor() as i64, (b.x / step).ceil() as i64);
    let (y0, y1) = ((a.y / step).floor() as i64, (b.y / step).ceil() as i64);
    if (x1 - x0) * (y1 - y0) > 20_000 {
        return;
    }
    // One screen point across, whatever the zoom.
    let r = (0.9 / camera.zoom) as f32;
    let mut path = Path::builder();
    for gy in y0..=y1 {
        for gx in x0..=x1 {
            let (x, y) = ((gx as f64 * step) as f32, (gy as f64 * step) as f32);
            path.move_to([x - r, y - r])
                .line_to([x + r, y - r])
                .line_to([x + r, y + r])
                .line_to([x - r, y + r])
                .close();
        }
    }
    canvas.fill(path.build(), color, FillRule::NonZero);
}
