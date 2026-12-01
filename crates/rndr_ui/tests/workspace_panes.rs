//! `Workspace` over a `PaneTree`: drag to split, live views that move with
//! their tab, close and collapse, focus between panes, maximize, resize.
use rndr_core::*;
use rndr_ui::drag::DropPlace;
use rndr_ui::panes::*;
use rndr_ui::tabs::{SplitDirection, TabId, TabSpec};
use rndr_ui::{UiId, UiPlugin};

fn app() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(Viewport::new(900.0, 500.0));
    let host = app.world_mut().spawn((Layout {
        width: Size::Px(900.0),
        height: Size::Px(500.0),
        ..Layout::column()
    },));
    (app, host)
}

/// Shell and Logs on the left, Notes on the right.
fn two_panes() -> PaneTree {
    PaneTree::single(
        vec![
            TabSpec::new(1, "Shell"),
            TabSpec::new(2, "Logs"),
            TabSpec::new(3, "Notes"),
        ],
        TabId(1),
    )
    .unwrap()
    .split(TabId(3), PaneId(1), SplitDirection::Right)
    .unwrap()
}

fn mount(app: &mut App, host: Entity, tree: &PaneTree, active: PaneId) -> WorkspaceHandle {
    let h = Workspace::mount(
        app.world_mut(),
        host,
        UiId(1),
        WorkspaceProps::new("Workspace"),
        tree,
        active,
    )
    .unwrap();
    app.update();
    app.update();
    h
}

enum Stroke {
    Press,
    Move,
    Release,
}

fn pointer(app: &mut App, at: [f32; 2], stroke: Stroke) {
    let p = match stroke {
        Stroke::Press => Pointer {
            position: at,
            press_at: Some(at),
            pressed: true,
            down: true,
            button: PointerButton::Left,
            ..Pointer::default()
        },
        Stroke::Move => Pointer {
            position: at,
            down: true,
            button: PointerButton::Left,
            ..Pointer::default()
        },
        Stroke::Release => Pointer {
            position: at,
            released: true,
            button: PointerButton::Left,
            ..Pointer::default()
        },
    };
    app.world_mut().resource_mut::<Input>().unwrap().pointer = p;
    app.update();
}

fn centre(world: &World, e: Entity) -> [f32; 2] {
    let r = world.get::<Rect>(e).copied().unwrap();
    [r.x + r.w * 0.5, r.y + r.h * 0.5]
}

/// Workspace events published by the frame after a gesture.
fn next_events(app: &mut App) -> Vec<WorkspaceEventKind> {
    app.update();
    events::<WorkspaceEvent>(app.world())
        .iter()
        .map(|e| e.kind.clone())
        .collect()
}

fn changed(events: &[WorkspaceEventKind]) -> Option<PaneTree> {
    events.iter().find_map(|e| match e {
        WorkspaceEventKind::Changed(t) => Some(t.clone()),
        _ => None,
    })
}

#[test]
fn each_tab_gets_a_view_inside_its_panel() {
    let (mut app, host) = app();
    let tree = two_panes();
    let h = mount(&mut app, host, &tree, PaneId(1));
    let w = app.world();
    for pane in tree.panes() {
        let strip = h.strip(w, pane.id).unwrap();
        for tab in &pane.tabs {
            let view = h.view(w, tab.id).unwrap();
            let panel = strip.panel(w, tab.id).unwrap();
            assert_eq!(w.get::<Parent>(view).map(|p| p.entity), Some(panel));
        }
    }
    assert!(Workspace::mount(
        app.world_mut(),
        host,
        UiId(1),
        WorkspaceProps::new("Workspace"),
        &tree,
        PaneId(77)
    )
    .is_err());
}

#[test]
fn dragging_a_tab_to_a_pane_edge_splits_and_its_live_view_moves_with_it() {
    let (mut app, host) = app();
    let tree = two_panes();
    let h = mount(&mut app, host, &tree, PaneId(1));
    // Live content in Logs' view: it must survive the move.
    let logs_view = h.view(app.world(), TabId(2)).unwrap();
    let content = app
        .world_mut()
        .spawn((Layout::column(), Label::new("tail -f")));
    set_parent(app.world_mut(), content, logs_view);
    let right = tree.pane_of(TabId(3)).unwrap();
    let left_strip = h.strip(app.world(), PaneId(1)).unwrap();
    let right_strip = h.strip(app.world(), right).unwrap();
    let from = centre(app.world(), left_strip.tab(app.world(), TabId(2)).unwrap());
    let body = *app.world().get::<Rect>(right_strip.body).unwrap();
    let edge = [body.x + body.w * 0.5, body.y + body.h - 8.0];
    pointer(&mut app, from, Stroke::Press);
    pointer(&mut app, edge, Stroke::Move);
    pointer(&mut app, edge, Stroke::Move);
    // While hovering the bottom edge, the cue covers the pane's lower half.
    let cue = children_of(app.world(), h.root)
        .into_iter()
        .find(|e| app.world().has::<Absolute>(*e))
        .unwrap();
    assert!(!app.world().has::<Hidden>(cue), "drop cue shows");
    let c = *app.world().get::<Rect>(cue).unwrap();
    assert!(c.y > body.y + body.h * 0.3, "lower half: {c:?} in {body:?}");
    pointer(&mut app, edge, Stroke::Release);
    let next = changed(&next_events(&mut app)).expect("split applied");
    assert_eq!(next.panes().len(), 3);
    let logs_pane = next.pane_of(TabId(2)).unwrap();
    assert!(logs_pane != PaneId(1) && logs_pane != right);
    // The host accepts it: same view entity, now in the new pane, content alive.
    mount(&mut app, host, &next, logs_pane);
    let w = app.world();
    assert_eq!(h.view(w, TabId(2)), Some(logs_view));
    let panel = h.strip(w, logs_pane).unwrap().panel(w, TabId(2)).unwrap();
    assert_eq!(w.get::<Parent>(logs_view).map(|p| p.entity), Some(panel));
    assert!(w.is_alive(content));
    assert_eq!(w.get::<Parent>(content).map(|p| p.entity), Some(logs_view));
    assert!(app.world().has::<Hidden>(cue), "cue hides after the drop");
}

#[test]
fn moving_a_tab_onto_another_strip_keeps_its_view() {
    let (mut app, host) = app();
    let tree = two_panes();
    let h = mount(&mut app, host, &tree, PaneId(1));
    let view = h.view(app.world(), TabId(1)).unwrap();
    let right = tree.pane_of(TabId(3)).unwrap();
    let next = tree
        .move_tab(TabId(1), right, Some(TabId(3)), DropPlace::After)
        .unwrap();
    mount(&mut app, host, &next, right);
    let w = app.world();
    assert_eq!(h.view(w, TabId(1)), Some(view));
    let panel = h.strip(w, right).unwrap().panel(w, TabId(1)).unwrap();
    assert_eq!(w.get::<Parent>(view).map(|p| p.entity), Some(panel));
}

#[test]
fn closing_asks_the_host_and_an_emptied_pane_collapses() {
    let (mut app, host) = app();
    let tree = two_panes();
    let h = mount(&mut app, host, &tree, PaneId(1));
    let right = tree.pane_of(TabId(3)).unwrap();
    let notes = h.view(app.world(), TabId(3)).unwrap();
    let shell = h.view(app.world(), TabId(1)).unwrap();
    // Ctrl/Cmd+W on the focused Notes tab asks to close it.
    let tab = h
        .strip(app.world(), right)
        .unwrap()
        .tab(app.world(), TabId(3))
        .unwrap();
    request_focus(app.world_mut(), tab);
    app.update();
    app.world_mut().resource_mut::<Input>().unwrap().keys = vec![KeyEvent::character(
        'w',
        Modifiers {
            super_key: cfg!(target_os = "macos"),
            ctrl: !cfg!(target_os = "macos"),
            ..Default::default()
        },
    )];
    app.update();
    let got = next_events(&mut app);
    assert!(
        got.contains(&WorkspaceEventKind::CloseRequested { tab: TabId(3) }),
        "{got:?}"
    );
    assert!(changed(&got).is_none(), "closing waits for the host");
    let next = tree.close_tab(TabId(3)).unwrap();
    mount(&mut app, host, &next, PaneId(1));
    assert!(h.strip(app.world(), right).is_none(), "pane collapsed");
    assert!(!app.world().is_alive(notes), "closed tab's view is dropped");
    assert!(app.world().is_alive(shell));
}

#[test]
fn focus_moves_to_the_neighbouring_pane() {
    let (mut app, host) = app();
    let tree = two_panes();
    let h = mount(&mut app, host, &tree, PaneId(1));
    let right = tree.pane_of(TabId(3)).unwrap();
    assert_eq!(
        h.focus_neighbor(app.world_mut(), SplitDirection::Left),
        None
    );
    assert_eq!(
        h.focus_neighbor(app.world_mut(), SplitDirection::Right),
        Some(right)
    );
    let notes_tab = h
        .strip(app.world(), right)
        .unwrap()
        .tab(app.world(), TabId(3));
    assert_eq!(app.world().resource::<Focus>().unwrap().entity, notes_tab);
    app.update();
    let got: Vec<_> = events::<WorkspaceEvent>(app.world())
        .iter()
        .map(|e| e.kind.clone())
        .collect();
    assert!(got.contains(&WorkspaceEventKind::Activated {
        pane: right,
        tab: TabId(3)
    }));
}

#[test]
fn maximize_shows_one_pane_and_keeps_the_others_alive() {
    let (mut app, host) = app();
    let tree = two_panes();
    let h = mount(&mut app, host, &tree, PaneId(1));
    let right = tree.pane_of(TabId(3)).unwrap();
    let notes = h.view(app.world(), TabId(3)).unwrap();
    h.toggle_maximize(app.world_mut(), PaneId(1)).unwrap();
    app.update();
    assert_eq!(h.maximized(app.world()), Some(PaneId(1)));
    assert!(h.strip(app.world(), right).is_none());
    let strip = h.strip(app.world(), PaneId(1)).unwrap();
    let r = app.world().get::<Rect>(strip.root).unwrap();
    assert!(r.w > 850.0, "fills the workspace: {r:?}");
    assert!(app.world().is_alive(notes), "hidden, not destroyed");
    h.toggle_maximize(app.world_mut(), PaneId(1)).unwrap();
    app.update();
    assert_eq!(h.maximized(app.world()), None);
    let panel = h
        .strip(app.world(), right)
        .unwrap()
        .panel(app.world(), TabId(3))
        .unwrap();
    assert_eq!(
        app.world().get::<Parent>(notes).map(|p| p.entity),
        Some(panel)
    );
}

#[test]
fn resizing_a_split_reports_the_new_ratio_and_keeps_the_layout() {
    let (mut app, host) = app();
    let tree = two_panes();
    let h = mount(&mut app, host, &tree, PaneId(1));
    let view = h.view(app.world(), TabId(1)).unwrap();
    let PaneNode::Split(split) = &tree.root else {
        panic!()
    };
    // The sash is the focusable slider between the panes.
    let sash = app
        .world()
        .entities_with::<Focusable>()
        .into_iter()
        .find(|e| {
            app.world()
                .get::<Semantics>(*e)
                .and_then(|s| s.name.as_deref())
                == Some("Resize panes left and right")
        })
        .expect("sash");
    request_focus(app.world_mut(), sash);
    app.update();
    app.world_mut().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(NamedKey::ArrowRight, Modifiers::default())];
    app.update();
    let next = changed(&next_events(&mut app)).expect("ratio change");
    let ratio = next.split_node(split.id).unwrap().ratio;
    assert!((ratio - 0.55).abs() < 1e-6, "{ratio}");
    mount(&mut app, host, &next, PaneId(1));
    assert_eq!(h.view(app.world(), TabId(1)), Some(view));
}

#[test]
fn a_single_tab_pane_can_hide_its_tab_bar() {
    let (mut app, host) = app();
    let tree = two_panes();
    let h = Workspace::mount(
        app.world_mut(),
        host,
        UiId(1),
        WorkspaceProps {
            hide_single_tab: true,
            ..WorkspaceProps::new("Workspace")
        },
        &tree,
        PaneId(1),
    )
    .unwrap();
    app.update();
    app.update();
    let right = tree.pane_of(TabId(3)).unwrap();
    let bar = |pane| {
        let strip = h.strip(app.world(), pane).unwrap();
        app.world().get::<Parent>(strip.scroll).unwrap().entity
    };
    assert!(app.world().has::<Hidden>(bar(right)), "one tab: no bar");
    assert!(!app.world().has::<Hidden>(bar(PaneId(1))), "two tabs: bar");
}

#[test]
fn a_pane_appearance_puts_glass_on_each_pane_and_clears_its_strip() {
    let (mut app, host) = app();
    let tree = two_panes();
    let face = rndr_ui::SurfaceAppearance::glass(Material::glass(), rndr_ui::Token::Content);
    let h = Workspace::mount(
        app.world_mut(),
        host,
        UiId(1),
        WorkspaceProps {
            pane_appearance: Some(face),
            ..WorkspaceProps::new("Workspace")
        },
        &tree,
        PaneId(1),
    )
    .unwrap();
    app.update();
    app.update();
    for pane in tree.panes() {
        let strip = h.strip(app.world(), pane.id).unwrap();
        assert_eq!(
            app.world().get::<rndr_ui::SurfaceAppearance>(strip.root),
            Some(&face)
        );
        assert!(app.world().has::<Radius>(strip.root));
        let tab = strip.tab(app.world(), pane.selected).unwrap();
        assert!(app.world().has::<Radius>(tab), "translucent strip");
    }
}
