//! `Sidebar`: host-owned selection over `NavigationRow`s, a glass pill that
//! follows the selected row, and the opaque fallback.
use rndr_core::*;
use rndr_ui::{controls::*, *};

fn item(id: u64, label: &str) -> SidebarItem {
    SidebarItem::new(UiId(id), label, HostIntent::Command(id)).icon(Icon::House)
}

fn props(selected: Option<u64>) -> SidebarProps {
    SidebarProps {
        sections: vec![
            SidebarSection::new(vec![item(1, "Home"), item(2, "Agents")]),
            SidebarSection::titled("Library", vec![item(3, "Projects")]),
        ],
        footer: vec![item(9, "Settings")],
        selected: selected.map(UiId),
        ..SidebarProps::new("Workspace")
    }
}

fn setup(selected: Option<u64>) -> (App, Entity, SidebarHandle) {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(InteractionMotion::snap());
    app.world_mut().insert_resource(Viewport::new(400., 500.));
    let host = app.world_mut().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::row()
    },));
    let sidebar = Sidebar::mount(app.world_mut(), host, UiId(7), props(selected)).unwrap();
    app.update();
    app.update();
    (app, host, sidebar)
}

fn row(app: &App, s: SidebarHandle, id: u64) -> Entity {
    s.row(app.world(), UiId(id)).unwrap().unwrap()
}

/// The visible pill: the one entity under the sidebar carrying glass appearance.
fn pill(app: &App, s: SidebarHandle) -> Option<Rect> {
    let mut stack = vec![s.root];
    while let Some(e) = stack.pop() {
        stack.extend(children_of(app.world(), e));
        if e != s.root
            && matches!(
                app.world().get::<SurfaceAppearance>(e),
                Some(SurfaceAppearance::Glass { .. })
            )
        {
            return (!app.world().has::<Hidden>(e)).then(|| *app.world().get::<Rect>(e).unwrap());
        }
    }
    None
}

#[test]
fn rows_report_selection_and_request_intents_while_the_host_owns_selection() {
    let (mut app, _, s) = setup(Some(1));
    let w = app.world();
    assert_eq!(
        w.get::<SelectedState>(row(&app, s, 1)).map(|s| s.0),
        Some(true)
    );
    assert_eq!(
        w.get::<SelectedState>(row(&app, s, 3)).map(|s| s.0),
        Some(false)
    );
    // The icon is not part of the accessible name.
    assert_eq!(
        w.get::<Semantics>(row(&app, s, 2))
            .and_then(|s| s.name.clone())
            .as_deref(),
        Some("Agents")
    );

    let projects = row(&app, s, 3);
    assert_eq!(
        try_activate(app.world_mut(), projects),
        ActivationResult::Accepted
    );
    let intents = take_action_intents(app.world_mut());
    assert_eq!(
        host_intent(app.world(), &intents[0]),
        Some(HostIntent::Command(3))
    );
    // Activation alone does not move selection.
    assert_eq!(s.selected(app.world()).unwrap(), Some(UiId(1)));
    s.select(app.world_mut(), Some(UiId(3))).unwrap();
    app.update();
    assert_eq!(
        app.world().get::<SelectedState>(projects).map(|s| s.0),
        Some(true)
    );
    assert_eq!(
        s.select(app.world_mut(), Some(UiId(42))),
        Err(UiError::InvalidProps)
    );
}

#[test]
fn glass_pill_sits_on_the_selected_row_and_follows_selection() {
    let (mut app, _, s) = setup(Some(1));
    let on = |app: &App, id| {
        let p = pill(app, s).expect("pill shown");
        let r = *app.world().get::<Rect>(row(app, s, id)).unwrap();
        (p.y - r.y).abs() < 0.5 && (p.h - r.h).abs() < 0.5
    };
    assert!(on(&app, 1));
    s.select(app.world_mut(), Some(UiId(9))).unwrap();
    for _ in 0..3 {
        app.update();
    }
    assert!(on(&app, 9), "the pill crosses sections to the footer");
    s.select(app.world_mut(), None).unwrap();
    app.update();
    assert!(pill(&app, s).is_none());
}

#[test]
fn reduced_transparency_and_high_contrast_use_the_solid_rows() {
    for reduce in [true, false] {
        let (mut app, _, s) = setup(Some(2));
        assert!(pill(&app, s).is_some());
        if reduce {
            app.world_mut().insert_resource(Transparency::Reduced);
        } else {
            let mut theme = app
                .world()
                .resource::<UiTheme>()
                .cloned()
                .unwrap_or_default();
            theme.contrast = Contrast::High;
            app.world_mut().insert_resource(theme);
        }
        app.update();
        app.update();
        assert!(pill(&app, s).is_none(), "no glass pill in the fallback");
        // The panel paints its opaque fallback instead of glass.
        assert!(!app.world().has::<Material>(s.root));
        assert_eq!(app.world().get::<Color>(s.root).map(|c| c.a), Some(1.0));
    }
}

#[test]
fn invalid_props_are_rejected_before_any_change() {
    let (mut app, host, _) = setup(None);
    let before = children_of(app.world(), host).len();
    for bad in [
        SidebarProps {
            title: " ".into(),
            ..props(None)
        },
        SidebarProps {
            footer: vec![item(1, "Duplicate")],
            ..props(None)
        },
        SidebarProps {
            selected: Some(UiId(77)),
            ..props(None)
        },
        SidebarProps {
            sections: vec![SidebarSection::new(vec![item(4, "")])],
            ..props(None)
        },
    ] {
        assert_eq!(
            Sidebar::mount(app.world_mut(), host, UiId(8), bad).err(),
            Some(UiError::InvalidProps)
        );
    }
    assert_eq!(children_of(app.world(), host).len(), before);
}

#[test]
fn updates_keep_rows_in_place_and_structure_changes_rebuild() {
    let (mut app, host, s) = setup(Some(1));
    let home = row(&app, s, 1);
    let mut renamed = props(Some(2));
    renamed.sections[0].items[0].label = "Start".into();
    let again = Sidebar::mount(app.world_mut(), host, UiId(7), renamed.clone()).unwrap();
    assert_eq!(again, s);
    app.update();
    assert_eq!(
        row(&app, s, 1),
        home,
        "same row entity after a label change"
    );
    assert_eq!(
        app.world()
            .get::<Semantics>(home)
            .and_then(|s| s.name.clone())
            .as_deref(),
        Some("Start")
    );
    assert_eq!(s.selected(app.world()).unwrap(), Some(UiId(2)));

    renamed.sections[0].items.push(item(4, "Memory"));
    Sidebar::mount(app.world_mut(), host, UiId(7), renamed).unwrap();
    app.update();
    assert!(
        !app.world().is_alive(home),
        "rows rebuilt for a new structure"
    );
    assert!(s.row(app.world(), UiId(4)).unwrap().is_some());

    s.destroy(app.world_mut()).unwrap();
    assert!(!app.world().is_alive(s.root));
    assert!(children_of(app.world(), host).is_empty());
}

#[test]
fn glass_hover_is_one_soft_capsule_tint_and_solid_rows_keep_their_corners() {
    let (mut app, _, s) = setup(Some(1));
    let settings = row(&app, s, 9);
    let r = *app.world().get::<Rect>(settings).unwrap();
    app.world_mut()
        .resource_mut::<Input>()
        .unwrap()
        .pointer
        .position = [r.x + 20., r.y + r.h / 2.];
    app.update();
    app.update();
    let w = app.world();
    let tint = w.get::<Color>(settings).unwrap();
    assert!(
        tint.a > 0.0 && tint.a < 0.1,
        "a soft tint on the row: {tint:?}"
    );
    assert_eq!(
        w.get::<Radius>(settings).map(|r| r.0),
        Some(r.h * 0.5),
        "capsule"
    );
    // Everything inside the row stays clear: no stacked tints.
    let mut inner = children_of(w, settings);
    let mut i = 0;
    while i < inner.len() {
        inner.extend(children_of(w, inner[i]));
        i += 1;
    }
    assert!(inner
        .iter()
        .filter_map(|e| w.get::<Color>(*e))
        .all(|c| c.a == 0.0));

    // Without glass the row is a normal control again, with its own corner.
    app.world_mut().insert_resource(Transparency::Reduced);
    app.update();
    app.update();
    assert_ne!(
        app.world().get::<Radius>(settings).map(|r| r.0),
        Some(r.h * 0.5)
    );
}

fn descendants(w: &World, e: Entity) -> Vec<Entity> {
    let mut all = children_of(w, e);
    let mut i = 0;
    while i < all.len() {
        all.extend(children_of(w, all[i]));
        i += 1;
    }
    all
}

#[test]
fn a_focused_glass_row_is_an_outline_with_a_clear_gap_and_its_usual_inside() {
    let (mut app, _, s) = setup(Some(1));
    let projects = row(&app, s, 3);
    app.world_mut().insert_resource(FocusVisible(true));
    assert!(request_focus(app.world_mut(), projects));
    app.update();
    app.update();
    let theme = UiTheme::default();
    let focus = theme.color(Token::Focus);
    let w = app.world();
    // The outer ring is a Focus stroke over a clear row, not a Focus fill.
    assert_eq!(
        w.get::<Border>(projects).copied(),
        Some(Border {
            color: focus,
            width: theme.focus_width()
        })
    );
    assert_eq!(w.get::<Color>(projects).map(|c| c.a), Some(0.0));
    let r = *w.get::<Rect>(projects).unwrap();
    assert_eq!(w.get::<Radius>(projects).map(|r| r.0), Some(r.h * 0.5));
    // The gap and the inside paint nothing: the glass shows, as at rest.
    let inner = descendants(w, projects);
    for e in &inner {
        if let Some(c) = w.get::<Color>(*e) {
            assert_eq!(c.a, 0.0, "gap and inside stay clear: {c:?}");
        }
    }
    // The label keeps its usual ink.
    let ink = theme.color(Token::Text);
    let label = inner
        .iter()
        .filter_map(|e| w.get::<Label>(*e))
        .find(|l| l.text == "Projects")
        .unwrap();
    assert_eq!(label.color, Some(ink));

    // Hovered while focused: the tint sits inside the gap, the gap stays clear.
    app.world_mut()
        .resource_mut::<Input>()
        .unwrap()
        .pointer
        .position = [r.x + 20., r.y + r.h / 2.];
    app.update();
    app.update();
    let w = app.world();
    assert_eq!(w.get::<Color>(projects).map(|c| c.a), Some(0.0));
    let gap = children_of(w, projects)[0];
    assert_eq!(w.get::<Color>(gap).map(|c| c.a), Some(0.0), "clear gap");
    let tinted: Vec<_> = descendants(w, projects)
        .into_iter()
        .filter_map(|e| w.get::<Color>(e).map(|c| c.a))
        .filter(|a| *a > 0.0)
        .collect();
    assert_eq!(tinted.len(), 1, "one soft tint inside: {tinted:?}");
    assert!(tinted[0] < 0.1);

    // Focus hidden: the stroke goes and the row is its glass self again.
    app.world_mut().insert_resource(FocusVisible(false));
    app.world_mut()
        .resource_mut::<Input>()
        .unwrap()
        .pointer
        .position = [-10., -10.];
    app.update();
    app.update();
    let w = app.world();
    assert!(w.get::<Border>(projects).is_none());
    assert!(descendants(w, projects)
        .iter()
        .filter_map(|e| w.get::<Color>(*e))
        .all(|c| c.a == 0.0));
}

#[test]
fn high_contrast_and_solid_rows_keep_the_filled_focus_ring() {
    for high_contrast in [true, false] {
        let (mut app, _, s) = setup(Some(1));
        let projects = row(&app, s, 3);
        if high_contrast {
            let theme = UiTheme {
                contrast: Contrast::High,
                ..Default::default()
            };
            apply_theme_bridge(app.world_mut(), theme);
        } else {
            app.world_mut().insert_resource(Transparency::Reduced);
        }
        app.world_mut().insert_resource(FocusVisible(true));
        assert!(request_focus(app.world_mut(), projects));
        app.update();
        app.update();
        let w = app.world();
        let theme = w.resource::<UiTheme>().cloned().unwrap_or_default();
        assert_eq!(
            w.get::<Color>(projects).copied(),
            Some(theme.color(Token::Focus)),
            "high contrast: {high_contrast}"
        );
        assert!(w.get::<Border>(projects).is_none());
    }
}
