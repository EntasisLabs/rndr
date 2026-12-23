//! A [`UiConsumer`] living in a [`World`]: events in, actions through
//! `handle`, the new view back on screen.

use rndr_core::{
    events, take_action_intents_matching, App, Entity, Schedule, Submitted, TextChanged, World,
};
use rndr_ui::desktop::SwitchChanged;
use rndr_ui::inputs::SliderChange;
use rndr_ui::selection::{SelectionChange, SelectionValue};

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
    let actions = actions(world, &surface.tree);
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
fn actions<A: Clone>(world: &mut World, tree: &Tree<A>) -> Vec<A> {
    let routes = &tree.routes;
    let mut actions = Vec::new();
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
        match (routes.get(&change.control), &change.value) {
            (Some(Route::Check(send)), SelectionValue::Checked(on)) => actions.push(send(*on)),
            (Some(Route::Choose(send)), SelectionValue::Selected(ids)) => {
                // A single select asks for one option, or none to clear.
                let picked = ids.first().and_then(|id| usize::try_from(id.0).ok());
                actions.extend(picked.and_then(|index| send(index)));
            }
            _ => {}
        }
    }
    for change in events::<SwitchChanged>(world) {
        if let Some(Route::Check(send)) = routes.get(&change.entity) {
            actions.push(send(change.checked));
        }
    }
    for change in events::<SliderChange>(world) {
        if let Some(Route::Slide(send)) = routes.get(&change.control) {
            actions.push(send(change.value));
        }
    }
    actions
}
