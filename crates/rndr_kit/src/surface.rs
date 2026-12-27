//! A [`UiConsumer`] living in a [`World`]: events in, actions through
//! `handle`, the new view back on screen.

use rndr_core::{
    events, hit_test, take_action_intents_matching, App, Entity, Focus, Input, Parent, Rect,
    Schedule, Submitted, TextChanged, World,
};
use rndr_ui::inputs::SliderChange;
use rndr_ui::selection::{SelectionChange, SelectionValue};

use crate::element::{PointerEvent, PointerKind};
use crate::mount::{Problem, Route, Tree};
use crate::tree::UiConsumer;

/// The screen and what it put on screen. One per screen type in a world.
struct Surface<C: UiConsumer> {
    parent: Entity,
    screen: C,
    tree: Tree<C::Action>,
}

/// Mount `screen` under `parent` and keep it on screen.
///
/// Every frame, after core has read input, the clicks, edits and checks on
/// this screen's widgets become actions. They go to
/// [`handle`](UiConsumer::handle) in the order they happened, and then the
/// view is described once and put on screen. Install `rndr_ui::UiPlugin`
/// first. `parent` needs a [`Layout`](rndr_core::Layout).
///
/// One screen of each type can live in a world. Mounting a second one of
/// the same type replaces the first.
pub fn mount<C>(app: &mut App, parent: Entity, screen: C)
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
{
    let world = app.world_mut();
    let replaced = world
        .local_mut::<Option<Surface<C>>>()
        .and_then(Option::take);
    if let Some(mut old) = replaced {
        old.tree.clear(world);
    } else {
        app.add_system_front(Schedule::Input, wheel::<C>);
        app.add_system(Schedule::Update, drive::<C>);
    }
    let world = app.world_mut();
    let mut surface = Surface {
        parent,
        screen,
        tree: Tree::new(),
    };
    surface.tree.sync(world, parent, surface.screen.view());
    world.insert_local(Some(surface));
}

/// The mounted screen of type `C`.
pub fn screen<C: UiConsumer + 'static>(world: &World) -> Option<&C> {
    let surface = world.local::<Option<Surface<C>>>()?.as_ref()?;
    Some(&surface.screen)
}

/// Change the mounted screen outside of an event, such as when a background
/// task finishes, then put its view on screen. `None` when there is none.
pub fn update<C, R>(world: &mut World, change: impl FnOnce(&mut C) -> R) -> Option<R>
where
    C: UiConsumer + 'static,
    C::Action: 'static,
{
    let mut surface = world.local_mut::<Option<Surface<C>>>()?.take()?;
    let result = change(&mut surface.screen);
    surface
        .tree
        .sync(world, surface.parent, surface.screen.view());
    world.insert_local(Some(surface));
    Some(result)
}

/// The entity on screen at `path` (`"toolbar/clear"`, `"items/7/done"`).
pub fn entity<C: UiConsumer + 'static>(world: &World, path: &str) -> Option<Entity> {
    let surface = world.local::<Option<Surface<C>>>()?.as_ref()?;
    surface.tree.entity(path)
}

/// Every path on screen, sorted.
pub(crate) fn paths<C: UiConsumer + 'static>(world: &World) -> Vec<String> {
    let Some(Some(surface)) = world.local::<Option<Surface<C>>>() else {
        return Vec::new();
    };
    let mut paths: Vec<String> = surface.tree.paths().map(str::to_owned).collect();
    paths.sort();
    paths
}

/// Widgets the last update could not mount. Each one that was already on
/// screen stays as it was; a new one is left out.
pub fn problems<C: UiConsumer + 'static>(world: &World) -> &[Problem] {
    match world.local::<Option<Surface<C>>>() {
        Some(Some(surface)) => &surface.tree.problems,
        _ => &[],
    }
}

/// Turn this frame's events into actions and apply them.
fn drive<C>(world: &mut World)
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
{
    let Some(mut surface) = world
        .local_mut::<Option<Surface<C>>>()
        .and_then(Option::take)
    else {
        return;
    };
    let actions = actions(world, &mut surface.tree);
    if !actions.is_empty() {
        for action in actions {
            surface.screen.handle(action);
        }
        surface
            .tree
            .sync(world, surface.parent, surface.screen.view());
    }
    world.insert_local(Some(surface));
}

/// Events are matched against the tree that was on screen when they happened.
fn actions<A: Clone>(world: &mut World, tree: &mut Tree<A>) -> Vec<A> {
    let mut actions = pointer(world, tree);
    let routes = &tree.routes;
    let pressed = take_action_intents_matching(world, |_, intent| {
        matches!(routes.get(&intent.entity), Some(Route::Press(_)))
    });
    for intent in pressed {
        if let Some(Route::Press(action)) = routes.get(&intent.entity) {
            actions.push(action.clone());
        }
    }
    for edit in events::<TextChanged>(world) {
        if let Some(Route::Field {
            change: Some(send), ..
        }) = routes.get(&edit.entity)
        {
            actions.push(send(edit.text.clone()));
        }
    }
    for submit in events::<Submitted>(world) {
        if let Some(Route::Field {
            submit: Some(send), ..
        }) = routes.get(&submit.entity)
        {
            actions.push(send(submit.text.clone()));
        }
    }
    for change in events::<SelectionChange>(world) {
        if let (Some(Route::Check(send)), SelectionValue::Checked(on)) =
            (routes.get(&change.control), &change.value)
        {
            actions.push(send(*on));
        }
    }
    slides(world, tree, &mut actions);
    actions
}

/// What the sliders of this screen were set to, and which one was let go.
fn slides<A: Clone>(world: &World, tree: &mut Tree<A>, actions: &mut Vec<A>) {
    for change in events::<SliderChange>(world) {
        if let Some(Route::Slide { change: send, .. }) = tree.routes.get(&change.control) {
            actions.push(send(change.value as f32));
            tree.sliding = Some(change.control);
        }
    }
    // A key changes it without the button.
    if world.resource::<Input>().is_some_and(|i| i.pointer.down) {
        return;
    }
    let route = tree
        .sliding
        .take()
        .and_then(|entity| tree.routes.get(&entity));
    if let Some(Route::Slide { release, .. }) = route {
        actions.extend(release.clone());
    }
}

/// The canvas under a point, if it reports the pointer.
fn canvas_at<A>(world: &World, tree: &Tree<A>, [x, y]: [f32; 2]) -> Option<Entity> {
    let hit = hit_test(world, x, y)?;
    // The drawing sits over the canvas that owns the route.
    let owner = world.get::<Parent>(hit).map(|p| p.entity);
    [Some(hit), owner]
        .into_iter()
        .flatten()
        .find(|e| matches!(tree.routes.get(e), Some(Route::Pointer(_))))
}

/// Take the wheel for a canvas before core scrolls what is around it.
fn wheel<C>(world: &mut World)
where
    C: UiConsumer + 'static,
    C::Action: 'static,
{
    let Some(input) = world.resource::<Input>() else {
        return;
    };
    let (scroll, at) = (input.scroll, input.pointer.position);
    if scroll == [0.0; 2] {
        return;
    }
    let tree = world.local::<Option<Surface<C>>>().and_then(Option::as_ref);
    let Some(entity) = tree.and_then(|s| canvas_at(world, &s.tree, at)) else {
        return;
    };
    if let Some(Some(surface)) = world.local_mut::<Option<Surface<C>>>() {
        surface.tree.wheel = Some((entity, scroll));
    }
    if let Some(input) = world.resource_mut::<Input>() {
        input.scroll = [0.0; 2];
    }
}

/// What the pointer did on this screen's canvases.
fn pointer<A>(world: &mut World, tree: &mut Tree<A>) -> Vec<A> {
    let Some(input) = world.resource::<Input>() else {
        return Vec::new();
    };
    let pointer = input.pointer;
    let mut actions = Vec::new();
    let mut send = |tree: &Tree<A>, entity, kind, position: [f32; 2]| {
        if let (Some(Route::Pointer(send)), Some(rect)) =
            (tree.routes.get(&entity), world.get::<Rect>(entity))
        {
            actions.push(send(PointerEvent {
                kind,
                at: [position[0] - rect.x, position[1] - rect.y],
                size: [rect.w, rect.h],
                button: pointer.button,
            }));
        }
    };
    let moved = tree.pointer != Some(pointer.position);
    if pointer.pressed && tree.captured.is_none() {
        let start = pointer.press_at.unwrap_or(pointer.position);
        tree.captured = canvas_at(world, tree, start);
        if let Some(entity) = tree.captured {
            send(tree, entity, PointerKind::Press, start);
            if start != pointer.position {
                send(tree, entity, PointerKind::Drag, pointer.position);
            }
        }
    } else if moved {
        match tree.captured {
            Some(entity) => send(tree, entity, PointerKind::Drag, pointer.position),
            None if !pointer.down => {
                // The world starts with a pointer at the corner that never moved.
                if let Some(entity) = tree
                    .pointer
                    .and_then(|_| canvas_at(world, tree, pointer.position))
                {
                    send(tree, entity, PointerKind::Hover, pointer.position);
                }
            }
            None => {}
        }
    }
    tree.pointer = Some(pointer.position);
    let pressed = pointer.pressed && tree.captured.is_some();
    if !pointer.down {
        if let Some(entity) = tree.captured.take() {
            send(tree, entity, PointerKind::Release, pointer.position);
        }
    }
    if let Some((entity, scroll)) = tree.wheel.take() {
        send(tree, entity, PointerKind::Scroll(scroll), pointer.position);
    }
    // As anywhere else, pressing here is how to leave a text field.
    if pressed
        && world
            .resource::<Focus>()
            .is_some_and(|f| f.entity.is_some())
    {
        world.insert_resource(Focus { entity: None });
    }
    actions
}
