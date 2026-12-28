//! A [`UiConsumer`] living in a [`World`]: events in, actions through
//! `handle`, the new view back on screen.

use crate::effects::{Cx, Running};
use rndr_core::{
    events, hit_test, take_action_intents_matching, App, Entity, Focus, Input, KeymapFired, Parent,
    Rect, Schedule, SecondaryPress, Submitted, TextChanged, World,
};
use rndr_ui::collections::{CollectionEvent, CollectionEventKind};
use rndr_ui::desktop::SwitchChanged;
use rndr_ui::inputs::{NumberChange, RangeChange, SliderChange, ToastEvent, ToastNotice};
use rndr_ui::menu::{open_menu, MenuAt, MenuPicked};
use rndr_ui::overlays::{OverlayClosed, OverlayHandle};
use rndr_ui::selection::{SelectionChange, SelectionValue};
use rndr_ui::split::SplitSashChange;
use rndr_ui::tabs::{TabStripEvent, TabStripEventKind};
use rndr_ui::UiError;

use crate::element::{PointerEvent, PointerKind};
use crate::mount::{Pointing, Problem, Route, Tree};
use crate::tree::UiConsumer;

/// The screen and what it put on screen. One per screen type in a world.
struct Surface<C: UiConsumer> {
    parent: Entity,
    screen: C,
    tree: Tree<C::Action>,
    /// What `handle` asked for that has not come back.
    running: Running<C::Action>,
}

/// `true` the first time it is asked in `world`: one field chrome system
/// serves every screen.
fn world_flag(world: &mut World) -> bool {
    struct Chrome;
    let first = world.local::<Chrome>().is_none();
    world.insert_local(Chrome);
    first
}

/// A root that fills the window and paints the theme's canvas, as a
/// window does. Snapshots then show what the window would, and glass on the
/// screen has a backdrop to bend.
pub(crate) fn window_root(world: &mut World) -> Entity {
    world.spawn((
        rndr_core::Layout {
            width: rndr_core::Size::Fill,
            height: rndr_core::Size::Fill,
            ..rndr_core::Layout::column()
        },
        rndr_ui::UiStyle {
            background: Some(rndr_ui::Token::Canvas.into()),
            ..rndr_ui::UiStyle::default()
        },
    ))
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
        if world_flag(app.world_mut()) {
            app.add_system(Schedule::Update, crate::mount::field_chrome);
            app.add_system(Schedule::Update, crate::mount::turn_flaps);
            app.add_system(Schedule::Update, crate::mount::turn_sheets);
        }
    }
    let world = app.world_mut();
    let mut surface = Surface {
        parent,
        screen,
        tree: Tree::new(),
        running: Running::default(),
    };
    let mut cx = Cx::new();
    surface.screen.start(&mut cx);
    surface.running.start(world, cx.take());
    surface.tree.sync(world, parent, surface.screen.view());
    focus_asked(world, &mut surface);
    world.insert_local(Some(surface));
}

/// The mounted screen of type `C`.
pub fn screen<C: UiConsumer + 'static>(world: &World) -> Option<&C> {
    let surface = world.local::<Option<Surface<C>>>()?.as_ref()?;
    Some(&surface.screen)
}

/// Change the mounted screen from outside, such as from one of the app's
/// own systems, then put its view on screen. `None` when there is none.
/// Work the screen starts itself is better asked for on
/// [`Cx`](crate::Cx), which brings the result back to `handle`.
pub fn update<C, R>(world: &mut World, change: impl FnOnce(&mut C) -> R) -> Option<R>
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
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
    surface
        .tree
        .entity(path)
        .or_else(|| surface.tree.calendar_event(world, path))
        .or_else(|| crate::list::entity::<C::Action>(world, path))
}

/// The item at `path` in the native menu bar, when the screen gave the
/// platform one.
pub(crate) fn app_item<C: UiConsumer + 'static>(
    world: &World,
    path: &str,
) -> Option<crate::mount::AppItem> {
    let surface = world.local::<Option<Surface<C>>>()?.as_ref()?;
    surface.tree.app_item(path)
}

/// The screen's command palette, when it has one.
pub(crate) fn palette<C: UiConsumer + 'static>(
    world: &World,
) -> Option<rndr_ui::palette::PaletteHandle> {
    let surface = world.local::<Option<Surface<C>>>()?.as_ref()?;
    surface.tree.routes.values().find_map(|route| match route {
        crate::mount::Route::Palette { handle, .. } => Some(*handle),
        _ => None,
    })
}

/// Every path on screen, sorted.
pub(crate) fn paths<C: UiConsumer + 'static>(world: &World) -> Vec<String> {
    let Some(Some(surface)) = world.local::<Option<Surface<C>>>() else {
        return Vec::new();
    };
    let mut paths: Vec<String> = surface.tree.paths().map(str::to_owned).collect();
    paths.extend(surface.tree.calendar_paths().map(str::to_owned));
    paths.extend(crate::list::paths::<C::Action>(world));
    paths.sort();
    paths
}

/// Widgets the last update could not mount, including those in the rows of
/// a list in view. Each one that was already on screen stays as it was; a
/// new one is left out.
pub fn problems<C: UiConsumer + 'static>(world: &World) -> Vec<Problem> {
    let mut out = match world.local::<Option<Surface<C>>>() {
        Some(Some(surface)) => surface.tree.problems.clone(),
        _ => Vec::new(),
    };
    out.extend(crate::list::problems::<C::Action>(world));
    out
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
    // What earlier asks produced, then what the user did this frame.
    let mut actions = surface.running.arrived(world);
    let mut forms = Vec::new();
    remember_branches(world, &mut surface.tree);
    actions.extend(surface.tree.file_drags(world));
    actions.extend(surface.tree.workspace_events(world));
    actions.extend(surface.tree.code_changes(world));
    surface.tree.diff_keys(world);
    surface.tree.date_nav(world);
    actions.extend(surface.tree.month_picks(world));
    actions.extend(surface.tree.calendar_nav(world));
    actions.extend(surface.tree.sheet_events(world));
    surface.tree.toolbar_widths(world);
    let mut pointing = std::mem::take(&mut surface.tree.pointing);
    actions.extend(self::actions(
        world,
        &surface.tree,
        &mut pointing,
        &mut forms,
    ));
    surface.tree.pointing = pointing;
    if !actions.is_empty() {
        let mut cx = Cx::new();
        for action in actions {
            surface.screen.handle(action, &mut cx);
            let asks = cx.take();
            surface.running.start(world, asks);
        }
        surface
            .tree
            .sync(world, surface.parent, surface.screen.view());
        // A submit that left errors sends focus to the first; an ask from
        // `handle` comes after, so it wins.
        surface.tree.focus_first_error(world, &forms);
        focus_asked(world, &mut surface);
    }
    world.insert_local(Some(surface));
}

/// Keep which branches the user opened or closed, for the next sync.
fn remember_branches<A: Clone + 'static>(world: &World, tree: &mut Tree<A>) {
    use rndr_ui::tree::{TreeEvent, TreeEventKind};
    let mut opened = Vec::new();
    for event in events::<TreeEvent>(world) {
        let TreeEventKind::Expanded(id, now) = event.kind else {
            continue;
        };
        if let Some(Route::Tree(route)) = tree.routes.get(&event.tree) {
            if let Some((_, path)) = route.nodes.get(&id) {
                opened.push((path.clone(), now));
            }
        }
    }
    for (path, now) in opened {
        tree.opened(&path, now);
    }
}

/// Events are matched against the tree that was on screen when they happened.
/// `forms` gets the forms they submitted.
fn actions<A: Clone + 'static>(
    world: &mut World,
    tree: &Tree<A>,
    pointing: &mut Pointing,
    forms: &mut Vec<Entity>,
) -> Vec<A> {
    // What the rows of lists send, alongside the screen's own.
    let rows = crate::list::routes::<A>(world);
    let routes = Routes {
        screen: &tree.routes,
        rows: &rows,
    };
    let routes = &routes;
    let mut actions = pointer(world, routes, pointing);
    let pressed = take_action_intents_matching(world, |_, intent| {
        matches!(
            routes.get(&intent.entity),
            Some(Route::Press(_) | Route::Menu { .. })
        )
    });
    for intent in pressed {
        forms.extend(tree.submits(intent.entity));
        match routes.get(&intent.entity) {
            Some(Route::Press(action)) => actions.push(action.clone()),
            Some(Route::Menu { entries, .. }) => {
                // Refused only when the button went or a modal covers it.
                let _ = open_menu(world, intent.entity, MenuAt::Below, entries);
            }
            _ => {}
        }
    }
    let fired = world
        .resource::<KeymapFired>()
        .map(|f| f.actions.clone())
        .unwrap_or_default();
    for name in fired {
        let Some((entity, item)) = crate::keys::target(world, &name) else {
            continue;
        };
        match (routes.get(&entity), item) {
            (Some(Route::Press(action)), None) => actions.push(action.clone()),
            (Some(Route::Menu { picks, .. }), Some(item)) => {
                actions.extend(picks.get(&item).cloned());
            }
            (Some(Route::Palette { handle, .. }), None) => {
                // Refused only when a modal covers the window.
                let _ = crate::mount::open_palette(world, *handle);
            }
            (Some(Route::Palette { picks, .. }), Some(item)) => {
                actions.extend(picks.get(&item).cloned());
            }
            _ => {}
        }
    }
    for recorded in events::<rndr_ui::ShortcutRecorded>(world) {
        let Some(Route::Recorder {
            keys,
            change,
            clear,
        }) = routes.get(&recorded.recorder)
        else {
            continue;
        };
        match recorded.shortcut.as_ref() {
            Some(stroke) => {
                // The keys the view already shows are its own echo.
                let shown = keys.as_deref().and_then(|k| crate::keys::read(k).ok());
                let same = shown.is_some_and(|s| s.as_slice() == std::slice::from_ref(stroke));
                if let (Some(text), Some(send), false) =
                    (crate::keys::written(stroke), change, same)
                {
                    actions.push(send(text));
                }
            }
            None => actions.extend(clear.clone().filter(|_| keys.is_some())),
        }
    }
    for event in events::<rndr_ui::tree::TreeEvent>(world) {
        use rndr_ui::tree::TreeEventKind;
        let Some(Route::Tree(route)) = routes.get(&event.tree) else {
            continue;
        };
        let place = |id| route.nodes.get(&id).map(|(index, _)| *index);
        match event.kind {
            // Not the one the view selected, which is its own echo.
            TreeEventKind::Selected(Some(id)) => {
                if let (Some(index), Some(send)) = (place(id), &route.select) {
                    if route.selected != Some(index) {
                        actions.extend(send(index));
                    }
                }
            }
            TreeEventKind::Activated(id) => {
                if let (Some(index), Some(send)) = (place(id), &route.activate) {
                    actions.extend(send(index));
                }
            }
            TreeEventKind::Reordered(moved) => {
                let to = crate::reorder::place(moved.place);
                if let (Some(from), Some(target), Some(to), Some(send)) =
                    (place(moved.id), place(moved.target), to, &route.moved)
                {
                    actions.extend(send((from, target, to)));
                }
            }
            _ => {}
        }
    }
    for picked in events::<rndr_ui::palette::PaletteActivated>(world).to_vec() {
        let point = world
            .get::<rndr_core::AnchoredPopup>(picked.palette)
            .map(|p| p.anchor);
        if let Some(Route::Palette { handle, picks }) = point.and_then(|p| routes.get(&p)) {
            if let Some(action) = picks.get(&picked.id.0) {
                actions.push(action.clone());
                handle.close(world);
            }
        }
    }
    for gone in events::<rndr_ui::palette::PaletteDismissed>(world).to_vec() {
        crate::mount::palette_closed(world, gone.palette);
    }
    for picked in events::<rndr_core::AppMenuPicked>(world) {
        actions.extend(tree.app_picks.get(&picked.item).cloned());
    }
    for press in events::<SecondaryPress>(world).to_vec() {
        if let Some(Route::Menu { entries, .. }) = routes.get(&press.entity) {
            // Refused only when a modal covers it.
            let _ = open_menu(world, press.entity, MenuAt::Point(press.at), entries);
        }
    }
    for picked in events::<MenuPicked>(world).to_vec() {
        let button = world
            .get::<rndr_core::AnchoredPopup>(picked.menu)
            .map(|p| p.anchor);
        if let Some(Route::Menu { picks, .. }) = button.and_then(|b| routes.get(&b)) {
            actions.extend(picks.get(&picked.item).cloned());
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
            forms.extend(tree.submits(submit.entity));
            actions.push(send(submit.text.clone()));
        }
    }
    for edit in events::<TextChanged>(world) {
        if let Some(Route::Find(route)) = routes.get(&edit.entity) {
            actions.extend(route.change.as_ref().map(|send| send(edit.text.clone())));
        }
    }
    for submit in events::<Submitted>(world) {
        if let Some(Route::Find(route)) = routes.get(&submit.entity) {
            actions.extend(route.next.clone());
        }
    }
    for cancel in events::<crate::mount::FindCancel>(world) {
        if let Some(Route::Find(route)) = routes.get(&cancel.field) {
            actions.extend(route.close.clone());
        }
    }
    for change in events::<SelectionChange>(world) {
        if let (Some(Route::Multi(route)), SelectionValue::Selected(ids)) =
            (routes.get(&change.control), &change.value)
        {
            actions.extend(route.change(ids));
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
    for picked in events::<rndr_ui::desktop::ComboBoxChanged>(world) {
        if let Some(Route::Combo(route)) = routes.get(&picked.root) {
            let index = usize::try_from(picked.id.0).ok();
            actions.extend(index.and_then(|index| route.pick(index)));
        }
    }
    for edit in events::<TextChanged>(world) {
        if let Some(Route::Combo(route)) = routes.get(&edit.entity) {
            actions.extend(route.text.as_ref().map(|send| send(edit.text.clone())));
        }
    }
    for submit in events::<Submitted>(world) {
        if let Some(Route::Combo(route)) = routes.get(&submit.entity) {
            if let Some(send) = &route.submit {
                forms.extend(tree.submits(submit.entity));
                actions.push(send(submit.text.clone()));
            }
        }
    }
    for change in events::<SwitchChanged>(world) {
        if let Some(Route::Check(send)) = routes.get(&change.entity) {
            actions.push(send(change.checked));
        }
    }
    for change in events::<NumberChange>(world) {
        if let Some(Route::Slide { change: send, .. }) = routes.get(&change.control) {
            actions.push(send(change.value));
        }
    }
    for change in events::<SplitSashChange>(world) {
        if let Some(Route::Resize { send, ratio }) = routes.get(&change.sash) {
            if (change.ratio - ratio).abs() > 1e-6 {
                actions.push(send(change.ratio));
            }
        }
    }
    for event in events::<rndr_ui::CalendarPicked>(world) {
        let Some(Route::Date { send, selected }) = routes.get(&event.control) else {
            continue;
        };
        if let (rndr_ui::CalendarPick::Day(day), Some(send)) = (event.pick, send) {
            // The day the view chose is its own echo.
            if *selected != Some(day) {
                actions.push(send(day));
            }
        }
    }
    for event in events::<rndr_ui::CalendarPicked>(world) {
        if let Some(Route::Calendar(route)) = routes.get(&event.control) {
            actions.extend(crate::mount::calendar_picked(world, route, event.pick));
        }
    }
    for event in events::<rndr_ui::CalendarDragged>(world) {
        if let Some(Route::Calendar(route)) = routes.get(&event.control) {
            actions.extend(crate::mount::calendar_dragged(route, event));
        }
    }
    for event in events::<rndr_ui::data::PropertyEvent>(world) {
        use rndr_ui::data::PropertyEventKind;
        let Some(Route::Inspector(commits)) = routes.get(&event.inspector) else {
            continue;
        };
        if let PropertyEventKind::CommitRequested { after, .. } = &event.kind {
            if let Some(send) = commits.get(&event.property.0) {
                actions.extend(send(after.clone()));
            }
        }
    }
    for change in events::<rndr_ui::ZoomChanged>(world) {
        let Some(Route::Zoom {
            change: each,
            commit,
        }) = routes.get(&change.source)
        else {
            continue;
        };
        actions.extend(each.as_ref().map(|send| send(change.view)));
        if change.committed {
            actions.extend(commit.as_ref().map(|send| send(change.view)));
        }
    }
    for change in events::<rndr_ui::ColorChanged>(world) {
        let Some(Route::Color {
            change: each,
            commit,
        }) = routes.get(&change.source)
        else {
            continue;
        };
        actions.extend(each.as_ref().map(|send| send(change.color)));
        if change.committed {
            actions.extend(commit.as_ref().map(|send| send(change.color)));
        }
    }
    for change in events::<SliderChange>(world) {
        if let Some(Route::Slide { change: send, .. }) = routes.get(&change.control) {
            actions.push(send(change.value));
            pointing.sliding = Some(change.control);
        }
    }
    // A key changes it without the button.
    if !world.resource::<Input>().is_some_and(|i| i.pointer.down) {
        let let_go = pointing.sliding.take();
        if let Some(Route::Slide { release, .. }) = let_go.and_then(|e| routes.get(&e)) {
            actions.extend(release.clone());
        }
    }
    for change in events::<RangeChange>(world) {
        if let Some(Route::Range(send)) = routes.get(&change.control) {
            actions.push(send((change.start, change.end)));
        }
    }
    for event in events::<ToastEvent>(world) {
        let Some(Route::Toast { undo, close }) = routes.get(&event.toast) else {
            continue;
        };
        if event.notice == ToastNotice::Undo {
            actions.extend(undo.clone());
        }
        actions.extend(close.clone());
    }
    let closed: Vec<OverlayClosed> = events::<OverlayClosed>(world).to_vec();
    for closed in closed {
        match routes.get(&closed.root) {
            Some(Route::Dialog(Some(close))) => actions.push(close.clone()),
            // The view still has it open, and nothing told the app.
            Some(Route::Dialog(None)) => {
                let _ = OverlayHandle { root: closed.root }.open(world, None);
            }
            _ => {}
        }
    }
    for event in events::<TabStripEvent>(world) {
        let Some(Route::Tabs { send, ids, shown }) = routes.get(&event.strip) else {
            continue;
        };
        if let TabStripEventKind::Activated(tab) = event.kind {
            let index = ids.iter().position(|id| *id == tab);
            // The tab already shown asks for nothing new.
            if let Some(index) = index.filter(|i| i != shown) {
                actions.extend(send(index));
            }
        }
    }
    for event in events::<rndr_ui::AccordionToggled>(world) {
        if let Some(Route::Accordion(toggles)) = routes.get(&event.accordion) {
            actions.extend(toggles.sent(event.section.0, event.open));
        }
    }
    for sent in events::<rndr_ui::ComposerSubmitted>(world) {
        if let Some(Route::Composer(send)) = routes.get(&sent.composer) {
            actions.push(send(sent.text.clone()));
        }
    }
    for event in events::<rndr_ui::data::SortRequested>(world) {
        let Some(Route::Sort { send, columns }) = routes.get(&event.table) else {
            continue;
        };
        let column = columns
            .iter()
            .find(|(id, _)| *id == event.sort.column)
            .map(|(_, name)| *name);
        if let Some(column) = column {
            let ascending = event.sort.direction == rndr_ui::data::SortDirection::Ascending;
            actions.push(send(crate::element::Sort { column, ascending }));
        }
    }
    for event in events::<CollectionEvent>(world) {
        let Some(Route::List(list)) = routes.get(&event.view) else {
            continue;
        };
        let key_of = |id| match &list.keys {
            Some(keys) => keys.get(&id).cloned(),
            None => crate::list::key::<A>(world, event.view, id),
        };
        if let CollectionEventKind::Reordered(moved) = event.kind {
            let Some((order, send)) = &list.moved else {
                continue;
            };
            let at = |id| order.iter().position(|known| *known == id);
            let place = crate::reorder::place(moved.place);
            if let (Some(from), Some(target), Some(place), Some(key), Some(onto)) = (
                at(moved.id),
                at(moved.target),
                place,
                key_of(moved.id),
                key_of(moved.target),
            ) {
                let to = crate::reorder::landing(from, target, place);
                actions.extend(send((key, onto, place, from, to)));
            }
            continue;
        }
        let (send, id) = match event.kind {
            // rndr_ui reports the selection the app set, too; only a new one is the user's.
            CollectionEventKind::Selected(Some(id)) if Some(id) != list.selected => {
                (&list.select, id)
            }
            CollectionEventKind::Activated(id) => (&list.activate, id),
            _ => continue,
        };
        let key = key_of(id);
        actions.extend(send.as_ref().zip(key).and_then(|(send, key)| send(key)));
    }
    actions
}

/// The canvas under a point, if it reports the pointer.
fn canvas_at<A>(world: &World, routes: &Routes<'_, A>, [x, y]: [f32; 2]) -> Option<Entity> {
    let hit = hit_test(world, x, y)?;
    // The drawing sits over the canvas that owns the route.
    let owner = world.get::<Parent>(hit).map(|p| p.entity);
    [Some(hit), owner]
        .into_iter()
        .flatten()
        .find(|e| matches!(routes.get(e), Some(Route::Pointer(_))))
}

/// Take the wheel for a canvas before core scrolls what is around it.
fn wheel<C>(world: &mut World)
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
{
    let Some(input) = world.resource::<Input>() else {
        return;
    };
    let (scroll, at) = (input.scroll, input.pointer.position);
    if scroll == [0.0; 2] {
        return;
    }
    let rows = crate::list::routes::<C::Action>(world);
    let surface = world.local::<Option<Surface<C>>>().and_then(Option::as_ref);
    let over = surface.and_then(|surface| {
        let routes = Routes {
            screen: &surface.tree.routes,
            rows: &rows,
        };
        canvas_at(world, &routes, at)
    });
    let Some(entity) = over else {
        return;
    };
    if let Some(Some(surface)) = world.local_mut::<Option<Surface<C>>>() {
        surface.tree.pointing.wheel = Some((entity, scroll));
    }
    if let Some(input) = world.resource_mut::<Input>() {
        input.scroll = [0.0; 2];
    }
}

/// What the pointer did on this screen's canvases.
fn pointer<A>(world: &mut World, routes: &Routes<'_, A>, state: &mut Pointing) -> Vec<A> {
    let Some(input) = world.resource::<Input>() else {
        return Vec::new();
    };
    let pointer = input.pointer;
    let mut actions = Vec::new();
    let mut send = |entity, kind, position: [f32; 2]| {
        if let (Some(Route::Pointer(send)), Some(rect)) =
            (routes.get(&entity), world.get::<Rect>(entity))
        {
            actions.push(send(PointerEvent {
                kind,
                at: [position[0] - rect.x, position[1] - rect.y],
                size: [rect.w, rect.h],
                button: pointer.button,
            }));
        }
    };
    let moved = state.last != Some(pointer.position);
    if pointer.pressed && state.captured.is_none() {
        let start = pointer.press_at.unwrap_or(pointer.position);
        state.captured = canvas_at(world, routes, start);
        if let Some(entity) = state.captured {
            send(entity, PointerKind::Press, start);
            if start != pointer.position {
                send(entity, PointerKind::Drag, pointer.position);
            }
        }
    } else if moved {
        match state.captured {
            Some(entity) => send(entity, PointerKind::Drag, pointer.position),
            None if !pointer.down => {
                // The world starts with a pointer at the corner that never moved.
                if let Some(entity) = state
                    .last
                    .and_then(|_| canvas_at(world, routes, pointer.position))
                {
                    send(entity, PointerKind::Hover, pointer.position);
                }
            }
            None => {}
        }
    }
    state.last = Some(pointer.position);
    let pressed = pointer.pressed && state.captured.is_some();
    if !pointer.down {
        if let Some(entity) = state.captured.take() {
            send(entity, PointerKind::Release, pointer.position);
        }
    }
    if let Some((entity, scroll)) = state.wheel.take() {
        send(entity, PointerKind::Scroll(scroll), pointer.position);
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

/// The screen's routes, then those inside list rows.
struct Routes<'a, A> {
    screen: &'a std::collections::HashMap<Entity, Route<A>>,
    rows: &'a std::collections::HashMap<Entity, Route<A>>,
}
impl<A> Routes<'_, A> {
    fn get(&self, entity: &Entity) -> Option<&Route<A>> {
        self.screen.get(entity).or_else(|| self.rows.get(entity))
    }
}

/// How many of the mounted screen's asks have not come back.
pub(crate) fn pending<C: UiConsumer + 'static>(world: &World) -> usize {
    world
        .local::<Option<Surface<C>>>()
        .and_then(Option::as_ref)
        .map_or(0, |surface| surface.running.pending())
}

/// The content of the workspace document whose tab is `header`.
pub(crate) fn doc_view<C: UiConsumer + 'static>(world: &World, header: Entity) -> Option<Entity> {
    let surface = world.local::<Option<Surface<C>>>()?.as_ref()?;
    surface.tree.doc_view(header)
}

/// Whether the mounted screen has a spawned task or stream still out.
pub(crate) fn asked_file<C: UiConsumer + 'static>(world: &World) -> bool {
    world
        .local::<Option<Surface<C>>>()
        .and_then(Option::as_ref)
        .is_some_and(|surface| surface.running.asked_file())
}

/// Whether the mounted screen has a spawned task or stream still out.
pub(crate) fn working<C: UiConsumer + 'static>(world: &World) -> bool {
    world
        .local::<Option<Surface<C>>>()
        .and_then(Option::as_ref)
        .is_some_and(|surface| surface.running.working())
}

/// Put focus where `handle` asked, or nowhere, now that its view is on
/// screen. Nothing there, or nothing that takes focus, is a problem.
fn focus_asked<C: UiConsumer>(world: &mut World, surface: &mut Surface<C>)
where
    C::Action: Clone + 'static,
{
    let Some(path) = surface.running.take_focus() else {
        return;
    };
    let Some(path) = path else {
        rndr_core::release_focus(world);
        return;
    };
    let target = surface
        .tree
        .entity(&path)
        .or_else(|| surface.tree.calendar_event(world, &path))
        .or_else(|| crate::list::entity::<C::Action>(world, &path));
    let error = match target {
        None => UiError::Stale,
        Some(entity) if rndr_core::request_focus(world, entity) => return,
        Some(_) => UiError::InvalidProps,
    };
    surface.tree.problems.push(Problem { path, error });
}
