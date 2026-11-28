//! Example-local components: state, geometry, semantics and native input policy.
//! No renderer/core API additions. The page mounts these rather than copies.
use rndr_core::*;

#[derive(Clone, Copy, Debug)]
pub struct GlassSurface {
    pub rect: Rect,
    pub radius: f32,
}
impl GlassSurface {
    pub const fn new(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Self {
        Self {
            rect: Rect { x, y, w, h },
            radius,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Material {
    pub strength: f32,
}
impl Default for Material {
    fn default() -> Self {
        Self { strength: 0.55 }
    }
}
impl Material {
    pub fn set(&mut self, value: f32) {
        if value.is_finite() {
            self.strength = value.clamp(0.0, 1.0);
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Slider {
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
}
impl Component for Slider {}
impl Slider {
    pub fn new(value: f32, min: f32, max: f32, step: f32) -> Self {
        assert!(min.is_finite() && max.is_finite() && min < max && step.is_finite() && step > 0.0);
        let mut slider = Self {
            value: min,
            min,
            max,
            step,
        };
        slider.set(value);
        slider
    }
    pub fn set(&mut self, value: f32) {
        if value.is_finite() {
            self.value = (self.min
                + ((value.clamp(self.min, self.max) - self.min) / self.step).round() * self.step)
                .clamp(self.min, self.max);
        }
    }
    pub fn fraction(self) -> f32 {
        (self.value - self.min) / (self.max - self.min)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Toggle {
    pub on: bool,
}
impl Component for Toggle {}
#[derive(Clone, Debug)]
pub struct Player {
    pub playing: bool,
    pub position: f32,
    pub duration: f32,
    pub track: usize,
    pub titles: Vec<String>,
}
impl Default for Player {
    fn default() -> Self {
        Self {
            playing: false,
            position: 42.0,
            duration: 180.0,
            track: 0,
            titles: vec![
                "A quieter kind of blue".into(),
                "Morning, in color".into(),
                "After the rain".into(),
            ],
        }
    }
}
impl Player {
    pub fn skip(&mut self, direction: isize) {
        self.track =
            (self.track as isize + direction).rem_euclid(self.titles.len() as isize) as usize;
        self.position = 0.0;
    }
    pub fn advance(&mut self, dt: f32) {
        if self.playing && dt.is_finite() && dt > 0.0 {
            self.position = (self.position + dt).min(self.duration);
            if self.position >= self.duration {
                self.playing = false;
            }
        }
    }
}
#[derive(Clone, Debug)]
pub struct Notification {
    pub visible: bool,
    pub title: String,
    pub body: String,
    pub count: u32,
}
impl Default for Notification {
    fn default() -> Self {
        Self {
            visible: true,
            title: "A little room to focus".into(),
            body: "Your workspace is ready.".into(),
            count: 1,
        }
    }
}
impl Notification {
    pub fn trigger(&mut self) {
        self.visible = true;
        self.count = self.count.saturating_add(1);
    }
    pub fn dismiss(&mut self) {
        self.visible = false;
    }
}

pub fn absolute(world: &mut World, parent: Entity, rect: Rect) -> Entity {
    let entity = world.spawn((
        Layout {
            width: Size::Px(rect.w),
            height: Size::Px(rect.h),
            ..Layout::column()
        },
        Absolute {
            left: Some(rect.x),
            top: Some(rect.y),
            ..Default::default()
        },
    ));
    set_parent(world, entity, parent);
    entity
}
pub fn button(
    world: &mut World,
    parent: Entity,
    rect: Rect,
    name: &str,
    handler: fn(&mut World, Entity),
) -> Entity {
    let entity = absolute(world, parent, rect);
    world.insert(entity, Button::new(name));
    world.insert(entity, Focusable);
    world.insert(entity, ReleaseActivation);
    world.insert(entity, ActivationHandler(handler));
    world.insert(
        entity,
        Semantics {
            name: Some(name.into()),
            ..Default::default()
        },
    );
    entity
}
pub fn toggle(world: &mut World, parent: Entity, rect: Rect, name: &str, on: bool) -> Entity {
    let entity = button(world, parent, rect, name, toggle_action);
    world.insert(entity, Toggle { on });
    publish_toggle(world, entity);
    entity
}
fn toggle_action(world: &mut World, entity: Entity) {
    let toggle = world.get_mut::<Toggle>(entity).unwrap();
    toggle.on = !toggle.on;
    publish_toggle(world, entity);
}
fn publish_toggle(world: &mut World, entity: Entity) {
    let on = world.get::<Toggle>(entity).unwrap().on;
    world.insert(
        entity,
        SelectionAccess {
            role: AccessRole::CheckBox,
            checked: Some(on),
            expanded: None,
            multiselect: false,
            controls: None,
            labelled_by: None,
            active_descendant: None,
        },
    );
}
pub fn slider(world: &mut World, parent: Entity, rect: Rect, name: &str, config: Slider) -> Entity {
    let entity = absolute(world, parent, rect);
    world.insert(entity, config);
    world.insert(entity, Focusable);
    world.insert(entity, KeyNavigation(slider_key));
    world.insert(entity, AccessMark(AccessRole::Slider));
    world.insert(
        entity,
        Semantics {
            name: Some(name.into()),
            description: "Drag, arrows, Shift-arrows, Page Up/Down, Home/End.".into(),
            readonly: false,
        },
    );
    publish_slider(world, entity);
    entity
}
fn editable(world: &World, entity: Entity) -> bool {
    let mut current = entity;
    for _ in 0..256 {
        if !interaction_visible(world, current)
            || world.has::<ControlDisabled>(current)
            || world.get::<Button>(current).is_some_and(|b| !b.enabled)
            || world.get::<Semantics>(current).is_some_and(|s| s.readonly)
        {
            return false;
        }
        match world.get::<Parent>(current) {
            Some(parent) => current = parent.entity,
            None => return true,
        }
    }
    false
}
pub fn set_slider(world: &mut World, entity: Entity, value: f32) {
    world.get_mut::<Slider>(entity).unwrap().set(value);
    publish_slider(world, entity);
}
fn publish_slider(world: &mut World, entity: Entity) {
    let s = *world.get::<Slider>(entity).unwrap();
    world.insert(
        entity,
        NumericAccess {
            value: s.value as f64,
            min: s.min as f64,
            max: s.max as f64,
            step: s.step as f64,
            jump: (s.step * 10.0) as f64,
            horizontal: true,
        },
    );
}
fn slider_key(world: &mut World, entity: Entity, event: &KeyEvent) -> bool {
    if event.released
        || event.synthetic
        || event.modifiers.ctrl
        || event.modifiers.super_key
        || event.modifiers.alt
    {
        return false;
    }
    let slider = *world.get::<Slider>(entity).unwrap();
    let step = slider.step * if event.modifiers.shift { 10.0 } else { 1.0 };
    let value = match event.logical {
        LogicalKey::Named(NamedKey::ArrowRight | NamedKey::ArrowUp) => slider.value + step,
        LogicalKey::Named(NamedKey::ArrowLeft | NamedKey::ArrowDown) => slider.value - step,
        LogicalKey::Named(NamedKey::PageUp) => slider.value + 10.0 * slider.step,
        LogicalKey::Named(NamedKey::PageDown) => slider.value - 10.0 * slider.step,
        LogicalKey::Named(NamedKey::Home) => slider.min,
        LogicalKey::Named(NamedKey::End) => slider.max,
        _ => return false,
    };
    if editable(world, entity) {
        set_slider(world, entity, value);
    }
    true
}
#[derive(Clone, Copy)]
struct Drag {
    entity: Entity,
    id: u64,
}
#[derive(Default)]
struct Capture(Option<Drag>);

/// Claim only actual controls; empty article/preview space retains native scroll.
pub fn owns_drag(world: &World, mut entity: Entity) -> bool {
    loop {
        if world.has::<Slider>(entity) || world.has::<Button>(entity) {
            return true;
        }
        match world.get::<Parent>(entity) {
            Some(parent) => entity = parent.entity,
            None => return false,
        }
    }
}
pub fn drive(world: &mut World) {
    let input = world.resource::<Input>().cloned().unwrap_or_default();
    if world.resource::<Capture>().is_none() {
        world.insert_resource(Capture::default());
    }
    if input.pointer.pressed && input.pointer.button == PointerButton::Left {
        let p = input.pointer.press_at.unwrap_or(input.pointer.position);
        let target =
            hit_test(world, p[0], p[1]).filter(|e| world.has::<Slider>(*e) && editable(world, *e));
        world.resource_mut::<Capture>().unwrap().0 = target.map(|entity| Drag {
            entity,
            id: input.pointer.id,
        });
        if let Some(entity) = target {
            request_focus(world, entity);
        }
    }
    if let Some(drag) = world.resource::<Capture>().unwrap().0 {
        if drag.id != input.pointer.id
            || !editable(world, drag.entity)
            || (!input.pointer.down && !input.pointer.released)
        {
            world.resource_mut::<Capture>().unwrap().0 = None;
        } else if let Some(rect) = world.get::<Rect>(drag.entity).copied() {
            let s = *world.get::<Slider>(drag.entity).unwrap();
            let f = ((input.pointer.position[0] - rect.x - 10.0) / (rect.w - 20.0).max(1.0))
                .clamp(0.0, 1.0);
            set_slider(world, drag.entity, s.min + f * (s.max - s.min));
        }
    }
    if input.pointer.released {
        world.resource_mut::<Capture>().unwrap().0 = None;
    }
    for request in events::<NumericAccessSet>(world).to_vec() {
        if world.has::<Slider>(request.entity) && editable(world, request.entity) {
            set_slider(world, request.entity, request.value as f32);
        }
    }
}
