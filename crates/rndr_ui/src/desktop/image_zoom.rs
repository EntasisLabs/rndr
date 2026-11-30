//! Image zoom and pan: an [`ImageZoom`] viewport over one texture.
//!
//! The viewport fills its parent and shows the whole image at zoom 1
//! (contained and centred; a small image stays at actual pixels). Drag to
//! pan, Ctrl/⌘ + wheel or pinch to zoom about the pointer, wheel to pan once
//! zoomed in, and double-click to toggle between fit and 2× (or actual
//! pixels when that is larger). With focus,
//! `+`/`-` zoom, `0` fits, `1` shows actual pixels and the arrow keys pan
//! (Shift for bigger steps). At fit the wheel passes on to scrolling
//! ancestors.
//!
//! The host keeps the [`ZoomPan`] and the viewer reports every change as
//! [`ZoomChanged`]; `committed` is set when a drag or pinch ends, on wheel
//! ticks, double-clicks and keys. Mounting with a different value adopts it;
//! remounting with the same value leaves the user's view alone. The image
//! is drawn as one [`ImageView`] cropped to the visible part, so it needs no
//! clip and keeps the viewer's corner radius.
use super::*;

/// A zoomable, pannable image viewport.
pub struct ImageZoom;

/// Where an [`ImageZoom`] looks: magnification over fit and the image point
/// at the viewport centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomPan {
    /// Magnification over fit. `1.0` shows the whole image.
    pub zoom: f32,
    /// Image point at the viewport centre, `0..=1` across the image.
    pub center: [f32; 2],
}

impl Default for ZoomPan {
    fn default() -> Self {
        Self::FIT
    }
}

impl ZoomPan {
    /// The whole image, centred.
    pub const FIT: Self = Self {
        zoom: 1.0,
        center: [0.5, 0.5],
    };

    /// Points per image pixel at zoom 1: the image contained in `view`, but
    /// never enlarged past actual pixels, so a small image shows sharp at its
    /// own size instead of stretched.
    pub fn fit_scale(view: [f32; 2], image: [f32; 2]) -> f32 {
        let s = (view[0] / image[0]).min(view[1] / image[1]);
        if s.is_finite() && s > 0.0 {
            s.min(1.0)
        } else {
            1.0
        }
    }

    /// Points per image pixel.
    pub fn scale(self, view: [f32; 2], image: [f32; 2]) -> f32 {
        Self::fit_scale(view, image) * self.zoom
    }

    /// The zoom that draws one image pixel per point.
    pub fn actual_pixels(view: [f32; 2], image: [f32; 2]) -> f32 {
        1.0 / Self::fit_scale(view, image)
    }

    /// Zoom kept in `1..=max_zoom`; the centre kept so the image covers the
    /// viewport on each axis it overflows, and centred on an axis it does not.
    pub fn clamped(self, view: [f32; 2], image: [f32; 2], max_zoom: f32) -> Self {
        let max = if max_zoom.is_finite() {
            max_zoom.max(1.0)
        } else {
            1.0
        };
        let zoom = if self.zoom.is_finite() {
            self.zoom.clamp(1.0, max)
        } else {
            1.0
        };
        let scale = Self::fit_scale(view, image) * zoom;
        let mut center = [0.5; 2];
        for axis in 0..2 {
            let shown = image[axis] * scale;
            let half = view[axis] * 0.5 / shown.max(f32::EPSILON);
            let c = self.center[axis];
            if shown > view[axis] + 0.01 && c.is_finite() {
                center[axis] = c.clamp(half, 1.0 - half);
            }
        }
        Self { zoom, center }
    }

    /// The image point (`0..=1`) under `at`, in points from the viewport's
    /// top-left.
    pub fn image_at(self, at: [f32; 2], view: [f32; 2], image: [f32; 2]) -> [f32; 2] {
        let scale = self.scale(view, image);
        [0, 1].map(|a| self.center[a] + (at[a] - view[a] * 0.5) / (image[a] * scale))
    }

    /// Zoom by `factor`, keeping the image point under `at` in place.
    pub fn zoomed_at(
        self,
        factor: f32,
        at: [f32; 2],
        view: [f32; 2],
        image: [f32; 2],
        max_zoom: f32,
    ) -> Self {
        self.pinched(factor, at, at, view, image, max_zoom)
    }

    /// Zoom by `factor` and move the image point under `from` to `to`, as two
    /// fingers that spread and slide together.
    fn pinched(
        self,
        factor: f32,
        from: [f32; 2],
        to: [f32; 2],
        view: [f32; 2],
        image: [f32; 2],
        max_zoom: f32,
    ) -> Self {
        let factor = if factor.is_finite() && factor > 0.0 {
            factor
        } else {
            1.0
        };
        let anchor = self.image_at(from, view, image);
        let zoom = Self {
            zoom: self.zoom * factor,
            ..self
        }
        .clamped(view, image, max_zoom)
        .zoom;
        let scale = Self::fit_scale(view, image) * zoom;
        let center = [0, 1].map(|a| anchor[a] - (to[a] - view[a] * 0.5) / (image[a] * scale));
        Self { zoom, center }.clamped(view, image, max_zoom)
    }

    /// Move the image by `delta` points (positive is right and down).
    pub fn panned(self, delta: [f32; 2], view: [f32; 2], image: [f32; 2], max_zoom: f32) -> Self {
        let scale = self.scale(view, image);
        let center = [0, 1].map(|a| self.center[a] - delta[a] / (image[a] * scale));
        Self { center, ..self }.clamped(view, image, max_zoom)
    }

    /// The visible part of the image: its rectangle in points from the
    /// viewport's top-left and the matching `uv` crop. Empty when nothing
    /// shows.
    pub fn placement(self, view: [f32; 2], image: [f32; 2]) -> (Rect, [f32; 4]) {
        let scale = self.scale(view, image);
        let mut lo = [0.0; 2];
        let mut hi = [0.0; 2];
        let mut uv = [0.0; 4];
        for a in 0..2 {
            let shown = image[a] * scale;
            let origin = view[a] * 0.5 - self.center[a] * shown;
            lo[a] = origin.max(0.0);
            hi[a] = (origin + shown).min(view[a]).max(lo[a]);
            uv[a] = ((lo[a] - origin) / shown).clamp(0.0, 1.0);
            uv[a + 2] = ((hi[a] - origin) / shown).clamp(0.0, 1.0);
        }
        let rect = Rect {
            x: lo[0],
            y: lo[1],
            w: hi[0] - lo[0],
            h: hi[1] - lo[1],
        };
        (rect, uv)
    }
}

/// An [`ImageZoom`]'s view changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomChanged {
    /// The [`ImageZoom`] root the host mounted.
    pub source: Entity,
    /// The new view, already clamped.
    pub view: ZoomPan,
    /// The user finished this change (drag or pinch ended, wheel, key).
    pub committed: bool,
}
impl Event for ZoomChanged {}

/// What an [`ImageZoom`] shows.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageZoomProps {
    /// Accessible name of the image ("Dune photo").
    pub label: String,
    /// Texture id, as for [`ImageView`].
    pub image: u64,
    /// Image size in pixels. Sets the aspect ratio and actual-pixel zoom.
    pub size: [f32; 2],
    /// Largest zoom over fit. Defaults to 8.
    pub max_zoom: f32,
    /// Corner radius of the viewport in points.
    pub radius: f32,
}
impl ImageZoomProps {
    /// A viewer for `image` of `size` pixels.
    pub fn new(label: impl Into<String>, image: u64, size: [f32; 2]) -> Self {
        Self {
            label: label.into(),
            image,
            size,
            max_zoom: 8.0,
            radius: Corner::Square.points(),
        }
    }
    /// Same viewer with a different zoom limit.
    pub fn max_zoom(mut self, max_zoom: f32) -> Self {
        self.max_zoom = max_zoom;
        self
    }
    /// Same viewer with rounded corners.
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }
}

/// Retained image viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageZoomHandle {
    /// Stable layout root; focusable and hit-tested.
    pub root: Entity,
    /// The cropped [`ImageView`].
    pub image: Entity,
}

const WHEEL_ZOOM: f32 = 0.005;
const KEY_ZOOM: f32 = 1.25;
const KEY_PAN: f32 = 40.0;
const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);
const DOUBLE_SLOP: f32 = 4.0;

#[derive(Clone, Debug)]
struct State {
    label: String,
    props: ImageZoomProps,
    view: ZoomPan,
    /// Last value the host mounted; a remount only adopts a different one.
    mounted: ZoomPan,
    image: Entity,
    /// Time and place of the last press, for double-click.
    last_press: Option<(std::time::Duration, [f32; 2])>,
}
impl Component for State {}

/// Pointer drag in progress: viewer and last pointer position.
#[derive(Clone, Copy, Default)]
struct ZoomDrag(Option<(Entity, [f32; 2], bool)>);

/// The viewer a pinch started over.
#[derive(Clone, Copy, Default)]
struct ZoomPinch(Option<Entity>);

/// The press is on a viewer, which owns the drag.
pub(crate) fn claims(world: &World, e: Entity) -> bool {
    world.has::<State>(e)
}

impl ImageZoom {
    /// Mount or reconcile by key with the view the host keeps.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: ImageZoomProps,
        value: ZoomPan,
    ) -> Result<ImageZoomHandle, UiError> {
        let sized = props.size.iter().all(|v| v.is_finite() && *v > 0.0);
        if props.label.trim().is_empty() || !sized {
            return Err(UiError::InvalidProps);
        }
        let root = match existing(world, parent, id, Family::ImageZoom)? {
            Some(root) => root,
            None => build(world, parent, id, &props, value),
        };
        let mut state = world.get::<State>(root).cloned().ok_or(UiError::Stale)?;
        state.label = props.label.trim().to_string();
        if state.mounted != value {
            state.mounted = value;
            state.view = value;
        }
        state.props = props;
        let handle = ImageZoomHandle {
            root,
            image: state.image,
        };
        world.insert(root, state);
        world.insert(root, AccessMark(AccessRole::Image));
        Ok(handle)
    }
}

fn build(
    world: &mut World,
    parent: Entity,
    id: UiId,
    props: &ImageZoomProps,
    value: ZoomPan,
) -> Entity {
    let root = root(
        world,
        parent,
        id,
        Family::ImageZoom,
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
    );
    world.insert(root, Focusable);
    world.insert(root, KeyNavigation(on_key));
    let image = world.spawn((
        box_size(0.0, 0.0),
        absolute(0.0, 0.0),
        ImageView::new(props.image),
        IgnorePointer,
    ));
    own(world, root, image, root);
    world.insert(
        root,
        State {
            label: String::new(),
            props: props.clone(),
            view: value,
            mounted: value,
            image,
            last_press: None,
        },
    );
    root
}

impl ImageZoomHandle {
    /// The view shown now, clamped to the viewport, including an
    /// uncommitted drag.
    pub fn view(self, world: &World) -> Result<ZoomPan, UiError> {
        let state = world.get::<State>(self.root).ok_or(UiError::Stale)?;
        Ok(match frame(world, self.root) {
            Some(view) => state
                .view
                .clamped(view, state.props.size, state.props.max_zoom),
            None => state.view,
        })
    }
    /// Destroy every owned entity.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        if !world.has::<State>(self.root) {
            return Err(UiError::Stale);
        }
        super::destroy(world, self.root);
        Ok(())
    }
}

fn frame(world: &World, root: Entity) -> Option<[f32; 2]> {
    let r = world.get::<Rect>(root)?;
    (r.w > 0.0 && r.h > 0.0).then_some([r.w, r.h])
}

/// Apply `f` to the clamped view and report it if it moved.
fn change(
    world: &mut World,
    root: Entity,
    committed: bool,
    f: impl FnOnce(ZoomPan, [f32; 2], [f32; 2], f32) -> ZoomPan,
) -> bool {
    let Some(view) = frame(world, root) else {
        return false;
    };
    let Some(state) = world.get_mut::<State>(root) else {
        return false;
    };
    let (size, max) = (state.props.size, state.props.max_zoom);
    let before = state.view.clamped(view, size, max);
    let after = f(before, view, size, max).clamped(view, size, max);
    state.view = after;
    let moved = after != before;
    if moved {
        send(
            world,
            ZoomChanged {
                source: root,
                view: after,
                committed,
            },
        );
    }
    moved
}

/// Report the current view as committed, as a drag or pinch ends.
fn finish(world: &mut World, root: Entity) {
    let Some(view) = frame(world, root) else {
        return;
    };
    let Some(state) = world.get::<State>(root) else {
        return;
    };
    let view = state
        .view
        .clamped(view, state.props.size, state.props.max_zoom);
    send(
        world,
        ZoomChanged {
            source: root,
            view,
            committed: true,
        },
    );
}

/// A key's edit of the clamped view, given the frame, image size and max zoom.
type KeyEdit = Box<dyn FnOnce(ZoomPan, [f32; 2], [f32; 2], f32) -> ZoomPan>;

/// Pointer position relative to `root`'s top-left.
fn local(world: &World, root: Entity, at: [f32; 2]) -> Option<[f32; 2]> {
    let r = world.get::<Rect>(root)?;
    Some([at[0] - r.x, at[1] - r.y])
}

fn hovered(world: &World, at: [f32; 2]) -> Option<Entity> {
    let hit = hit_test(world, at[0], at[1])?;
    ancestor_with::<State>(world, hit)
}

/// Midpoint of the two touches a synthesized pinch follows (the two lowest
/// ids, as in [`GestureState`]); `None` for a trackpad pinch.
fn touch_centroid(world: &World) -> Option<[f32; 2]> {
    let pointers = world.resource::<Pointers>()?;
    let mut down: Vec<&Contact> = pointers
        .iter()
        .filter(|c| c.kind == PointerKind::Touch && c.down)
        .collect();
    down.sort_by_key(|c| c.id);
    let [a, b] = [down.first()?, down.get(1)?];
    Some([
        (a.position[0] + b.position[0]) * 0.5,
        (a.position[1] + b.position[1]) * 0.5,
    ])
}

/// Pinch about the touch centroid, or the mouse for a trackpad pinch. The
/// viewer under it at the start keeps the whole gesture.
fn pinch(world: &mut World, mouse: [f32; 2]) {
    for gesture in events::<Gesture>(world).to_vec() {
        let at = touch_centroid(world).unwrap_or(mouse);
        let held = world.resource::<ZoomPinch>().and_then(|p| p.0);
        let target = match gesture.phase {
            GesturePhase::Started => None,
            _ => held.filter(|r| world.get::<State>(*r).is_some()),
        }
        .or_else(|| hovered(world, at).filter(|r| interaction_visible(world, *r)));
        let done = matches!(gesture.phase, GesturePhase::Ended | GesturePhase::Cancelled);
        world.insert_resource(ZoomPinch(target.filter(|_| !done)));
        let Some(root) = target else {
            continue;
        };
        let to = local(world, root, at).unwrap_or([0.0; 2]);
        let from = [to[0] - gesture.pan[0], to[1] - gesture.pan[1]];
        change(world, root, false, |v, view, size, max| {
            v.pinched(gesture.pinch, from, to, view, size, max)
        });
        if done {
            finish(world, root);
        }
    }
}

/// Wheel and pinch over a viewer. Runs at Input front, before scrolling,
/// and consumes the wheel only when the view moved.
pub(crate) fn wheel(world: &mut World) {
    let Some(input) = world.resource::<Input>().cloned() else {
        return;
    };
    let at = input.pointer.position;
    pinch(world, at);
    let Some(root) = hovered(world, at) else {
        return;
    };
    if !interaction_visible(world, root) {
        return;
    }
    let local_at = local(world, root, at).unwrap_or([0.0; 2]);
    let mut scroll = input.scroll.map(|v| if v.is_finite() { v } else { 0.0 });
    if scroll == [0.0, 0.0] {
        return;
    }
    let consumed = if input.ctrl || input.super_key {
        let factor = (-(scroll[0] + scroll[1]) * WHEEL_ZOOM).exp();
        change(world, root, true, |v, view, size, max| {
            v.zoomed_at(factor, local_at, view, size, max)
        });
        true
    } else {
        if input.shift && scroll[0] == 0.0 {
            scroll = [scroll[1], 0.0];
        }
        change(world, root, true, |v, view, size, max| {
            v.panned([-scroll[0], -scroll[1]], view, size, max)
        })
    };
    if consumed {
        if let Some(input) = world.resource_mut::<Input>() {
            input.scroll = [0.0, 0.0];
        }
    }
}

/// Drag to pan and double-click to toggle zoom, during Input like the other
/// controls, so hosts read [`ZoomChanged`] in the same frame's Update.
pub(crate) fn drive(world: &mut World) {
    let Some(pointer) = world.resource::<Input>().map(|i| i.pointer) else {
        return;
    };
    let now = world.resource::<Time>().map(|t| t.now).unwrap_or_default();
    if pointer.pressed && pointer.button == PointerButton::Left {
        let at = pointer.press_at.unwrap_or(pointer.position);
        if let Some(root) = hovered(world, at).filter(|r| interaction_visible(world, *r)) {
            request_focus(world, root);
            let last = world
                .get_mut::<State>(root)
                .and_then(|s| s.last_press.replace((now, at)));
            let double = last.is_some_and(|(t, p)| {
                now.saturating_sub(t) <= DOUBLE_CLICK
                    && (p[0] - at[0]).abs() <= DOUBLE_SLOP
                    && (p[1] - at[1]).abs() <= DOUBLE_SLOP
            });
            if double {
                if let Some(s) = world.get_mut::<State>(root) {
                    s.last_press = None;
                }
                let local_at = local(world, root, at).unwrap_or([0.0; 2]);
                change(world, root, true, |v, view, size, max| {
                    if v.zoom > 1.0 + 1e-3 {
                        ZoomPan::FIT
                    } else {
                        let target = ZoomPan::actual_pixels(view, size).max(2.0);
                        v.zoomed_at(target / v.zoom, local_at, view, size, max)
                    }
                });
                world.insert_resource(ZoomDrag(None));
                return;
            }
            world.insert_resource(ZoomDrag(Some((root, at, false))));
        }
    }
    let Some((root, last, moved)) = world.resource::<ZoomDrag>().and_then(|d| d.0) else {
        return;
    };
    if pointer.down {
        let delta = [pointer.position[0] - last[0], pointer.position[1] - last[1]];
        let moved = change(world, root, false, |v, view, size, max| {
            v.panned(delta, view, size, max)
        }) || moved;
        if moved {
            world.insert_resource(CursorStyle::Grabbing);
        }
        world.insert_resource(ZoomDrag(Some((root, pointer.position, moved))));
    } else {
        world.insert_resource(ZoomDrag(None));
        if moved {
            finish(world, root);
            world.insert_resource(CursorStyle::Arrow);
        }
    }
}

fn on_key(world: &mut World, root: Entity, key: &KeyEvent) -> bool {
    if key.released || key.synthetic || !world.has::<State>(root) {
        return false;
    }
    let step = if key.modifiers.shift {
        KEY_PAN * 5.0
    } else {
        KEY_PAN
    };
    let ch = key
        .text
        .as_deref()
        .and_then(|t| t.chars().next())
        .or(match key.logical {
            LogicalKey::Character(c) => Some(c),
            _ => None,
        });
    let centre = |view: [f32; 2]| [view[0] * 0.5, view[1] * 0.5];
    let edit: KeyEdit = match (&key.logical, ch) {
        (_, Some('+' | '=')) => {
            Box::new(move |v, view, size, max| v.zoomed_at(KEY_ZOOM, centre(view), view, size, max))
        }
        (_, Some('-' | '_')) => Box::new(move |v, view, size, max| {
            v.zoomed_at(1.0 / KEY_ZOOM, centre(view), view, size, max)
        }),
        (_, Some('0')) => Box::new(|_, _, _, _| ZoomPan::FIT),
        (_, Some('1')) => Box::new(|v, view, size, _| ZoomPan {
            zoom: ZoomPan::actual_pixels(view, size),
            ..v
        }),
        (LogicalKey::Named(named), _) => {
            let delta = match named {
                NamedKey::ArrowLeft => [step, 0.0],
                NamedKey::ArrowRight => [-step, 0.0],
                NamedKey::ArrowUp => [0.0, step],
                NamedKey::ArrowDown => [0.0, -step],
                _ => return false,
            };
            Box::new(move |v, view, size, max| v.panned(delta, view, size, max))
        }
        _ => return false,
    };
    change(world, root, true, edit);
    true
}

/// Image crop, placement and spoken zoom.
pub(crate) fn sync(world: &mut World) {
    for root in world.entities_with::<State>() {
        let s = world.get::<State>(root).cloned().unwrap();
        let Some(view) = frame(world, root) else {
            continue;
        };
        let shown = s.view.clamped(view, s.props.size, s.props.max_zoom);
        let (rect, uv) = shown.placement(view, s.props.size);
        if world.get::<Layout>(s.image).map(|l| (l.width, l.height))
            != Some((Size::Px(rect.w), Size::Px(rect.h)))
        {
            world.insert(s.image, box_size(rect.w, rect.h));
        }
        world.insert(s.image, absolute(rect.x, rect.y));
        world.insert(
            s.image,
            ImageView {
                image: s.props.image,
                uv,
                radius: s.props.radius,
            },
        );
        set_hidden(world, s.image, rect.w <= 0.0 || rect.h <= 0.0);
        let percent = (shown.scale(view, s.props.size) * 100.0).round();
        name(world, root, &format!("{}, {percent}%", s.label));
    }
}
