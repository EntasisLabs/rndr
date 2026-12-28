//! Keeps a [`View`] on screen: entities that stay are updated in place, new
//! ones are mounted, and removed ones fade out before core despawns them.
//!
//! A node keeps its entity while its path and element stay the same: its
//! name in the container, or its key in a `for`. Buttons and checkboxes are
//! `rndr_ui` widgets mounted under a stable [`UiId`]; a text field is core's
//! own, so its draft, caret, IME and undo stay with core.

use std::collections::{HashMap, HashSet};

use rndr_core::motion::{self, Anim, Curve, Easing, LayoutMotion, Transition};
use rndr_core::{
    children_of, replace_field_text, set_parent, Absolute, CapturesKeys, Children, EffectSlot,
    Entity, Focusable, Hidden, Label, Layout, Opacity, OwnsDrag, Placeholder, Radius, Scroll,
    Semantics, Size, SurfaceSlot, TextField as CoreField, TextOverflow, TextStyle, World,
};
use rndr_paint::{Affine, CanvasPainter, CanvasRegistry};
use rndr_ui::controls::{Button as UiButton, ButtonProps, HostIntent};
use rndr_ui::inputs::{NumberRange, Slider as UiSlider, SliderProps, Tooltip, TooltipHandle};
use rndr_ui::selection::{Checkbox as UiCheckbox, SelectionProps};
use rndr_ui::{Corner, Space, Typography, UiError, UiId, UiRecipe, UiStyle, UiTheme};

use crate::element::{
    Button, Canvas, Checkbox, Draw, Element, PointerEvent, Send, Slider, Stack, Text, TextField,
};
use crate::style::Style;
use crate::tree::{Content, Key, View};

/// How a removed node leaves.
const EXIT: Transition = Transition::fade();
/// How a node added after the first mount arrives.
const ENTER: Transition = Transition::fade();
/// How rows glide when their neighbours come and go.
const GLIDE: Anim = Anim::new(Curve::tween(0.2, Easing::EaseInOut));
/// Ids handed to `rndr_ui`, kept away from small numbers an app might use.
const FIRST_ID: u64 = 0x6b69_7400_0000_0000;

/// What an entity sends.
pub(crate) enum Route<A> {
    Press(A),
    Field {
        change: Option<Send<String, A>>,
        submit: Option<Send<String, A>>,
    },
    Check(Send<bool, A>),
    Pointer(Send<PointerEvent, A>),
    Slide {
        change: Send<f32, A>,
        release: Option<A>,
    },
}

/// A widget that could not be mounted, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Where it is in the view, as [`View::find`] takes it.
    pub path: String,
    /// What `rndr_ui` refused.
    pub error: UiError,
}

/// The mounted copy of one view.
pub(crate) struct Tree<A> {
    root: Option<Node>,
    next_id: u64,
    pub routes: HashMap<Entity, Route<A>>,
    paths: HashMap<String, Entity>,
    canvases: Vec<u64>,
    /// The canvas a held button started on.
    pub captured: Option<Entity>,
    /// The slider that changed since the button went down.
    pub sliding: Option<Entity>,
    /// Where the pointer was last frame.
    pub pointer: Option<[f32; 2]>,
    /// Scrolling a canvas has claimed this frame.
    pub wheel: Option<(Entity, [f32; 2])>,
    pub problems: Vec<Problem>,
    mounted_once: bool,
    /// What shows when the pointer rests on a button.
    hints: HashMap<Entity, TooltipHandle>,
    /// Inside a stack whose children come and go without fading.
    instant: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Column,
    Row,
    Text,
    Button,
    TextField,
    Checkbox,
    Canvas,
    Slider,
}

struct Node {
    entity: Entity,
    kind: Kind,
    id: UiId,
    style: Style,
    slots: Vec<(&'static str, Slot)>,
}

enum Slot {
    One(Node),
    Rows(Vec<(Key, Node)>),
}

impl<A> Tree<A> {
    pub fn new() -> Self {
        Self {
            root: None,
            next_id: FIRST_ID,
            routes: HashMap::new(),
            paths: HashMap::new(),
            canvases: Vec::new(),
            captured: None,
            sliding: None,
            pointer: None,
            wheel: None,
            problems: Vec::new(),
            mounted_once: false,
            hints: HashMap::new(),
            instant: false,
        }
    }

    /// Every path on screen.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.paths.keys().map(String::as_str)
    }

    /// The entity at `path`, when it is on screen.
    pub fn entity(&self, path: &str) -> Option<Entity> {
        self.paths.get(path).copied()
    }

    /// Make the screen under `parent` match `view`.
    pub fn sync(&mut self, world: &mut World, parent: Entity, view: View<A>) {
        self.routes.clear();
        self.paths.clear();
        self.problems.clear();
        let old = self.root.take();
        let mut path = String::new();
        // The parent is the app's; its other children keep their order.
        let before = std::mem::take(&mut self.canvases);
        self.root = self.node(world, parent, old, view, &mut path, false);
        for id in before {
            if !self.canvases.contains(&id) {
                forget_canvas(world, id);
            }
        }
        let on_screen: HashSet<Entity> = self.paths.values().copied().collect();
        self.drop_hints(world, |button| !on_screen.contains(&button));
        self.mounted_once = true;
    }

    /// Take everything off screen at once.
    pub fn clear(&mut self, world: &mut World) {
        self.drop_hints(world, |_| true);
        if let Some(root) = self.root.take() {
            rndr_core::despawn(world, root.entity);
        }
        for id in std::mem::take(&mut self.canvases) {
            forget_canvas(world, id);
        }
        self.routes.clear();
        self.paths.clear();
    }

    /// Hints are not inside their button, so they don't go with it.
    fn drop_hints(&mut self, world: &mut World, gone: impl Fn(Entity) -> bool) {
        for (_, tip) in self.hints.extract_if(|button, _| gone(*button)) {
            if tip.detach(world).is_err() && world.is_alive(tip.root) {
                rndr_core::despawn(world, tip.root);
            }
        }
    }

    fn node(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Node>,
        view: View<A>,
        path: &mut String,
        row: bool,
    ) -> Option<Node> {
        let kind = kind(&view.element);
        let old = match old {
            Some(old) if old.kind == kind && world.is_alive(old.entity) => Some(old),
            Some(old) => {
                retire(world, old, self.instant);
                None
            }
            None => None,
        };
        let (old, id, mut style, mut slots) = match old {
            Some(n) => (Some(n.entity), n.id, n.style, n.slots),
            None => {
                self.next_id += 1;
                (None, UiId(self.next_id), Style::new(), Vec::new())
            }
        };
        let mounted = match view.element {
            Element::Column(stack) | Element::Row(stack) => {
                let state = (&mut style, &mut slots);
                self.stack(world, parent, old, kind, state, stack, path)
            }
            Element::Text(text) => self.text(world, parent, old, &mut style, text),
            Element::Button(button) => self.button(world, parent, id, button),
            Element::TextField(field) => self.field(world, parent, old, field),
            Element::Checkbox(check) => self.checkbox(world, parent, id, check),
            Element::Canvas(canvas) => self.canvas(world, parent, old, id, canvas),
            Element::Slider(slider) => self.slider(world, parent, id, slider),
        };
        let entity = match mounted {
            Ok(entity) => entity,
            Err(error) => {
                self.problems.push(Problem {
                    path: path.clone(),
                    error,
                });
                // A widget that was on screen stays as it was.
                let entity = old?;
                self.paths.insert(path.clone(), entity);
                return Some(Node {
                    entity,
                    kind,
                    id,
                    style,
                    slots,
                });
            }
        };
        if old.is_none() {
            if row {
                world.insert(entity, LayoutMotion(GLIDE));
            }
            if self.mounted_once && !self.instant {
                motion::enter(world, entity, ENTER);
            }
        }
        self.paths.insert(path.clone(), entity);
        Some(Node {
            entity,
            kind,
            id,
            style,
            slots,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn stack(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        kind: Kind,
        (style, slots): (&mut Style, &mut Vec<(&'static str, Slot)>),
        stack: Stack<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let axis = match kind {
            Kind::Row => Layout::row(),
            _ => Layout::column(),
        };
        let layout = Layout {
            gap: stack.gap,
            padding: stack.style.padding.unwrap_or(stack.padding),
            width: stack.width,
            height: stack.height,
            ..axis
        };
        let align = rndr_core::Align {
            justify: stack.justify,
            items: stack.align,
        };
        let entity = match old {
            Some(entity) => {
                world.insert(entity, layout);
                world.insert(entity, align);
                entity
            }
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let entity = world.spawn((layout, align));
                set_parent(world, entity, parent);
                entity
            }
        };
        if !stack.scroll {
            world.remove::<Scroll>(entity);
        } else if !world.has::<Scroll>(entity) {
            // Later, or it would jump back to the top.
            world.insert(entity, Scroll::default());
        }
        apply_style(world, entity, style, &stack.style, None);
        *style = stack.style;

        let outside = self.instant;
        self.instant |= stack.instant;
        let mut old: HashMap<&'static str, Slot> = std::mem::take(slots).into_iter().collect();
        let mut order = Vec::new();
        let base = path.len();
        for slot in stack.slots {
            path.truncate(base);
            if base > 0 {
                path.push('/');
            }
            path.push_str(slot.name);
            let previous = old.remove(slot.name);
            let next = match (slot.content, previous) {
                (Content::One(view), previous) => {
                    let previous = match previous {
                        Some(Slot::One(n)) => Some(n),
                        Some(rows) => {
                            retire_slot(world, rows, self.instant);
                            None
                        }
                        None => None,
                    };
                    self.node(world, entity, previous, *view, path, false)
                        .map(Slot::One)
                }
                (Content::Rows(rows), previous) => {
                    let mut previous: HashMap<Key, Node> = match previous {
                        Some(Slot::Rows(rows)) => rows.into_iter().collect(),
                        Some(one) => {
                            retire_slot(world, one, self.instant);
                            HashMap::new()
                        }
                        None => HashMap::new(),
                    };
                    let list_path = path.len();
                    let mut seen = HashSet::new();
                    let mut next = Vec::new();
                    for (key, view) in rows.list {
                        if !seen.insert(key.clone()) {
                            // A repeated key would share one entity between two rows.
                            self.problems.push(Problem {
                                path: format!("{path}/{key}"),
                                error: UiError::IdentityConflict,
                            });
                            continue;
                        }
                        path.truncate(list_path);
                        path.push('/');
                        path.push_str(&key.to_string());
                        let old_row = previous.remove(&key);
                        if let Some(row) = self.node(world, entity, old_row, view, path, true) {
                            next.push((key, row));
                        }
                    }
                    path.truncate(list_path);
                    for (_, gone) in previous {
                        retire(world, gone, self.instant);
                    }
                    Some(Slot::Rows(next))
                }
            };
            if let Some(next) = next {
                match &next {
                    Slot::One(n) => order.push(n.entity),
                    Slot::Rows(rows) => order.extend(rows.iter().map(|(_, n)| n.entity)),
                }
                slots.push((slot.name, next));
            }
        }
        path.truncate(base);
        for (_, gone) in old {
            retire_slot(world, gone, self.instant);
        }
        self.instant = outside;
        place(world, entity, &order);
        Ok(entity)
    }

    fn text(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        style: &mut Style,
        text: Text,
    ) -> Result<Entity, UiError> {
        let role = text.role.unwrap_or(Typography::Reading);
        let entity = match old {
            Some(entity) => {
                let label = world.get_mut::<Label>(entity).ok_or(UiError::Stale)?;
                if label.text != text.content {
                    label.text = text.content;
                }
                world.insert(entity, text_recipe(role));
                entity
            }
            None => rndr_ui::text(world, parent, &text.content, role)?,
        };
        apply_style(world, entity, style, &text.style, Some(role));
        *style = text.style;
        Ok(entity)
    }

    fn button(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        button: Button<A>,
    ) -> Result<Entity, UiError> {
        let alone = button.only_icon && button.icon.is_some();
        let shown = match button.icon {
            Some(icon) if alone => icon.scalar().to_string(),
            Some(icon) => format!("{} {}", icon.scalar(), button.label),
            None => button.label.clone(),
        };
        let mut hint = button.hint;
        if hint.is_empty() && alone {
            hint.clone_from(&button.label);
        }
        let mut props = ButtonProps::new(shown, HostIntent::Command(id.0));
        props.name = Some(button.label);
        props.variant = button.variant;
        props.enabled = button.enabled && button.on_press.is_some();
        let entity = UiButton::mount(world, parent, id, props)?.root;
        hug(world, entity);
        if hint.trim().is_empty() {
            self.drop_hints(world, |button| button == entity);
        } else {
            let tip = Tooltip::attach(world, entity, &hint)?;
            self.hints.insert(entity, tip);
        }
        if let Some(action) = button.on_press.filter(|_| button.enabled) {
            self.routes.insert(entity, Route::Press(action));
        }
        Ok(entity)
    }

    fn field(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        field: TextField<A>,
    ) -> Result<Entity, UiError> {
        if field.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let entity = if let Some(entity) = old {
            if let Some(value) = &field.value {
                let typed = world.get::<Label>(entity).ok_or(UiError::Stale)?;
                if typed.text != *value {
                    replace_field_text(world, entity, value);
                }
            }
            entity
        } else {
            if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                return Err(UiError::Stale);
            }
            let entity = world.spawn((
                Layout {
                    min_height: 32.0,
                    ..Layout::column()
                },
                Label::new(field.value.clone().unwrap_or_default()),
                CoreField,
                Focusable,
                CapturesKeys,
                UiRecipe(UiStyle {
                    padding: Some(Space::X8),
                    corner: Some(Corner::Control),
                    typography: Some(Typography::Label),
                    ..UiStyle::foreground_backing()
                }),
            ));
            set_parent(world, entity, parent);
            entity
        };
        if let Some(layout) = world.get_mut::<Layout>(entity) {
            layout.width = field.width;
            layout.min_width = match field.width {
                Size::Fill => 120.0,
                _ => 0.0,
            };
        }
        world.insert(
            entity,
            Semantics {
                name: Some(field.label),
                description: String::new(),
                readonly: false,
            },
        );
        if field.placeholder.is_empty() {
            world.remove::<Placeholder>(entity);
        } else {
            world.insert(entity, Placeholder::new(field.placeholder));
        }
        if field.on_change.is_some() || field.on_submit.is_some() {
            let route = Route::Field {
                change: field.on_change,
                submit: field.on_submit,
            };
            self.routes.insert(entity, route);
        }
        Ok(entity)
    }

    fn checkbox(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        check: Checkbox<A>,
    ) -> Result<Entity, UiError> {
        let mut props = SelectionProps::new(check.label);
        props.enabled = check.enabled && check.on_change.is_some();
        let entity = UiCheckbox::mount(world, parent, id, props, check.checked)?.root;
        if let Some(send) = check.on_change.filter(|_| check.enabled) {
            self.routes.insert(entity, Route::Check(send));
        }
        Ok(entity)
    }

    fn slider(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        slider: Slider<A>,
    ) -> Result<Entity, UiError> {
        let mut props = SliderProps::new(slider.label);
        props.enabled = slider.enabled && slider.on_change.is_some();
        let [min, max] = [slider.min, slider.max].map(f64::from);
        props.range = NumberRange {
            min,
            max,
            step: (max - min) / 100.0,
            page: (max - min) / 10.0,
        };
        let handle = UiSlider::mount(world, parent, id, props, slider.value.into())?;
        let (entity, track) = (handle.root, handle.track(world));
        // `rndr_ui` writes the label over it.
        for child in children_of(world, entity) {
            if Some(child) != track {
                world.insert(child, Hidden);
            }
        }
        // The part after the thumb has no colour of its own, and is hard to see.
        let after = track.and_then(|track| children_of(world, track).pop());
        if let Some(after) = after {
            let line = UiStyle {
                background: Some(rndr_ui::Token::StrongStroke.into()),
                corner: Some(Corner::Compact),
                ..UiStyle::default()
            };
            world.insert(after, UiRecipe(line));
        }
        world.insert(entity, OwnsDrag);
        if let Some(change) = slider.on_change.filter(|_| slider.enabled) {
            let release = slider.on_release;
            self.routes.insert(entity, Route::Slide { change, release });
        }
        Ok(entity)
    }

    fn canvas(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        id: UiId,
        canvas: Canvas<A>,
    ) -> Result<Entity, UiError> {
        let layout = Layout {
            width: canvas.width,
            height: canvas.height,
            ..Layout::column()
        };
        let entity = match old {
            Some(entity) => {
                world.insert(entity, layout);
                entity
            }
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                // The drawing is a child so that it paints over the effect.
                let entity = world.spawn((layout, OwnsDrag));
                let over = world.spawn((
                    Layout {
                        width: Size::Fill,
                        height: Size::Fill,
                        ..Layout::column()
                    },
                    Absolute::fill(0.0),
                    SurfaceSlot { id: id.0 },
                ));
                set_parent(world, over, entity);
                set_parent(world, entity, parent);
                entity
            }
        };
        match canvas.effect {
            Some(effect) => {
                let slot = EffectSlot {
                    animated: canvas.animated,
                    ..EffectSlot::new(effect)
                };
                world.insert(entity, slot);
            }
            None => drop(world.remove::<EffectSlot>(entity)),
        }
        world.insert(
            entity,
            Semantics {
                name: Some(canvas.label),
                description: String::new(),
                readonly: false,
            },
        );
        self.canvases.push(id.0);
        if let Some(draw) = canvas.draw {
            if world.resource::<CanvasRegistry>().is_none() {
                world.insert_resource(CanvasRegistry::new());
            }
            if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
                registry.insert(id.0, Painter { id: id.0, entity });
            }
            if world.local::<Draws>().is_none() {
                world.insert_local(Draws::default());
            }
            if let Some(draws) = world.local_mut::<Draws>() {
                draws.0.insert(id.0, draw);
            }
        } else {
            forget_canvas(world, id.0);
        }
        if let Some(send) = canvas.on_pointer {
            self.routes.insert(entity, Route::Pointer(send));
        }
        Ok(entity)
    }
}

/// What each canvas on screen draws. Painters are `Send`, and what a view
/// captures may not be, so the closures stay here.
#[derive(Default)]
struct Draws(HashMap<u64, Draw>);

struct Painter {
    id: u64,
    entity: Entity,
}

impl CanvasPainter for Painter {
    fn paint(&self, world: &World, canvas: &mut rndr_paint::Canvas) {
        let draw = world.local::<Draws>().and_then(|d| d.0.get(&self.id));
        let rect = world.get::<rndr_core::Rect>(self.entity);
        if let (Some(draw), Some(rect)) = (draw, rect) {
            canvas.push_transform(Affine::translate(rect.x, rect.y));
            draw(world, canvas, [rect.w, rect.h]);
            canvas.pop_transform();
        }
    }
}

fn forget_canvas(world: &mut World, id: u64) {
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        registry.remove(id);
    }
    if let Some(draws) = world.local_mut::<Draws>() {
        draws.0.remove(&id);
    }
}

fn kind<A>(element: &Element<A>) -> Kind {
    match element {
        Element::Column(_) => Kind::Column,
        Element::Row(_) => Kind::Row,
        Element::Text(_) => Kind::Text,
        Element::Button(_) => Kind::Button,
        Element::TextField(_) => Kind::TextField,
        Element::Checkbox(_) => Kind::Checkbox,
        Element::Canvas(_) => Kind::Canvas,
        Element::Slider(_) => Kind::Slider,
    }
}

/// Size a button to its label. rndr_ui's button fills the width and wraps
/// its label, and inside a row that measures as no room at all: the label
/// disappears. Same workaround as grapheme-ui's; it belongs in rndr_ui.
fn hug(world: &mut World, entity: Entity) {
    if let Some(layout) = world.get_mut::<Layout>(entity) {
        layout.width = Size::Hug;
    }
    if let Some(label) = world.get_mut::<Label>(entity) {
        label.overflow = TextOverflow::Visible;
    }
    for child in children_of(world, entity) {
        hug(world, child);
    }
}

/// Fade `node` out, or drop it at once. Core despawns it when the fade ends.
fn retire(world: &mut World, node: Node, instant: bool) {
    if instant {
        rndr_core::despawn(world, node.entity);
    } else if world.is_alive(node.entity) {
        // Out of the tab order and the accessibility tree while it leaves.
        world.remove::<Focusable>(node.entity);
        motion::exit(world, node.entity, EXIT);
    }
}

fn retire_slot(world: &mut World, slot: Slot, instant: bool) {
    match slot {
        Slot::One(node) => retire(world, node, instant),
        Slot::Rows(rows) => rows
            .into_iter()
            .for_each(|(_, node)| retire(world, node, instant)),
    }
}

fn is_leaving(world: &World, entity: Entity) -> bool {
    world
        .get::<motion::Motion>(entity)
        .is_some_and(motion::Motion::is_exiting)
}

/// Put `order` first among `parent`'s children in that order. A child that is
/// fading out stays after the child it followed, so it leaves from where it was.
fn place(world: &mut World, parent: Entity, order: &[Entity]) {
    let Some(current) = world.get::<Children>(parent).map(|c| c.list.clone()) else {
        return;
    };
    let wanted: HashSet<Entity> = order.iter().copied().collect();
    let mut after: HashMap<Option<Entity>, Vec<Entity>> = HashMap::new();
    let mut others = Vec::new();
    let mut anchor = None;
    for entity in current {
        if wanted.contains(&entity) {
            anchor = Some(entity);
        } else if is_leaving(world, entity) {
            after.entry(anchor).or_default().push(entity);
        } else {
            // Not ours: an app's own child under the same parent keeps its place at the end.
            others.push(entity);
        }
    }
    let mut next = after.remove(&None).unwrap_or_default();
    for entity in order {
        next.push(*entity);
        next.extend(after.remove(&Some(*entity)).unwrap_or_default());
    }
    // Leavers whose anchor left too.
    next.extend(after.into_values().flatten());
    next.extend(others);
    if let Some(children) = world.get_mut::<Children>(parent) {
        children.list = next;
    }
}

fn text_recipe(role: Typography) -> UiRecipe {
    let quiet = matches!(
        role,
        Typography::Secondary | Typography::Caption | Typography::Overline
    );
    UiRecipe(UiStyle {
        foreground: Some(
            if quiet {
                rndr_ui::Token::Secondary
            } else {
                rndr_ui::Token::Text
            }
            .into(),
        ),
        typography: Some(role),
        ..UiStyle::default()
    })
}

/// Apply `style`, undoing whatever `was` set that `style` no longer does.
fn apply_style(
    world: &mut World,
    entity: Entity,
    was: &Style,
    style: &Style,
    text: Option<Typography>,
) {
    if style.fill.is_some() || style.color.is_some() {
        world.insert(
            entity,
            UiStyle {
                background: style.fill,
                foreground: style.color,
                ..UiStyle::default()
            },
        );
    } else if was.fill.is_some() || was.color.is_some() {
        world.remove::<UiStyle>(entity);
    }
    match style.radius {
        Some(points) => world.insert(entity, Radius(points)),
        None if was.radius.is_some() => drop(world.remove::<Radius>(entity)),
        None => {}
    }
    match style.opacity {
        Some(amount) => world.insert(entity, Opacity(amount)),
        None if was.opacity.is_some() => drop(world.remove::<Opacity>(entity)),
        None => {}
    }
    if let (Some(role), true) = (text, style.size.is_some() || was.size.is_some()) {
        let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
        let mut font: TextStyle = theme.typography(role);
        if let Some(size) = style.size {
            font.size = size;
        }
        world.insert(entity, font);
    }
}
