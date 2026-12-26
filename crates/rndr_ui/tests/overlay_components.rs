//! Headless state/input/layout evidence, not native IME or screen-reader certification.
use rndr_core::*;
use rndr_ui::collections::{ItemId, VirtualViewHandle};
use rndr_ui::palette::PaletteProps;
use rndr_ui::*;
use std::time::Duration;
fn setup() -> (Sim, Entity) {
    let mut s = Sim::new();
    s.app.add_plugin(UiPlugin);
    s.world().insert_resource(Viewport::new(640., 480.));
    let root = s.world().spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 16.,
            gap: 12.,
            ..Layout::column()
        },
        Focusable,
        TabStop(false),
    ));
    s.update();
    (s, root)
}
fn combo(s: &mut Sim, root: Entity) -> ComboBoxHandle {
    let mut disabled = ComboOption::new(2, "Unavailable");
    disabled.enabled = false;
    let mut props = PaletteProps::new("Environment");
    props.width = 280.;
    props.list_height = 128.;
    ComboBox::mount(
        s.world(),
        root,
        UiId(10),
        props,
        &[
            ComboOption::new(1, "Alpha"),
            disabled,
            ComboOption::new(3, "Beta"),
        ],
    )
    .unwrap()
}
fn press(s: &mut Sim, key: NamedKey) {
    s.world().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(key, Modifiers::default())];
    s.update();
}
fn type_text(s: &mut Sim, text: &str) {
    s.world().resource_mut::<Input>().unwrap().keys = text
        .chars()
        .map(|c| KeyEvent::character(c, Modifiers::default()))
        .collect();
    s.update();
}
fn point(s: &mut Sim, p: [f32; 2]) {
    s.world().resource_mut::<Input>().unwrap().pointer.position = p;
    s.update();
}
fn center(s: &Sim, e: Entity) -> [f32; 2] {
    let r = s.app.world().get::<Rect>(e).unwrap();
    [r.x + r.w / 2., r.y + r.h / 2.]
}
fn click(s: &mut Sim, p: [f32; 2]) {
    {
        let i = s.world().resource_mut::<Input>().unwrap();
        i.pointer.position = p;
        i.pointer.press_at = Some(p);
        i.pointer.pressed = true;
        i.pointer.down = true;
    }
    s.update();
    {
        let i = s.world().resource_mut::<Input>().unwrap();
        i.pointer.position = p;
        i.pointer.pressed = false;
        i.pointer.down = false;
        i.pointer.released = true;
    }
    s.update();
}
fn node(w: &World, e: Entity) -> AccessNode {
    access_tree(w)
        .nodes
        .into_iter()
        .find(|n| n.id == access_id(e))
        .unwrap()
}
#[test]
fn combo_highlight_is_not_selection_and_enter_commits_skipping_disabled() {
    let (mut s, root) = setup();
    let h = combo(&mut s, root);
    s.update();
    request_focus(s.world(), h.field);
    s.update();
    let view = VirtualViewHandle { root: h.list };
    assert_eq!(h.selected(s.app.world()), None);
    assert_eq!(view.active(s.app.world()), Some(ItemId(1)));
    press(&mut s, NamedKey::ArrowDown);
    assert_eq!(view.active(s.app.world()), Some(ItemId(3)));
    // The highlighted row is tinted; the rest stay clear. Highlight is not selection.
    let fill = |id| {
        let row = view.row(s.app.world(), ItemId(id)).unwrap().root;
        match s.app.world().get::<UiStyle>(row).unwrap().background {
            Some(UiColor::Explicit(c)) => c.a,
            other => panic!("expected an explicit row fill, got {other:?}"),
        }
    };
    assert!(fill(3) > 0.0, "highlighted row is tinted");
    assert_eq!(fill(1), 0.0, "other rows stay clear");
    assert_eq!(h.selected(s.app.world()), None);
    assert!(events::<ComboBoxChanged>(s.app.world()).is_empty());
    assert_eq!(node(s.app.world(), h.field).role, AccessRole::ComboBox);
    assert_eq!(node(s.app.world(), h.list).role, AccessRole::ListBox);
    let access = s.app.world().get::<SelectionAccess>(h.field).unwrap();
    assert_eq!(access.controls, Some(h.list));
    assert!(access.active_descendant.is_some());
    press(&mut s, NamedKey::Enter);
    assert_eq!(h.selected(s.app.world()), Some(ItemId(3)));
    assert_eq!(h.text(s.app.world()).as_deref(), Some("Beta"));
    assert!(s.app.world().has::<Hidden>(h.popup));
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(h.field)
    );
    s.update();
    assert_eq!(events::<ComboBoxChanged>(s.app.world()).len(), 1);
}
#[test]
fn combo_filters_draft_escape_restores_and_tab_does_not_commit() {
    let (mut s, root) = setup();
    let h = combo(&mut s, root);
    h.set_selected(s.world(), Some(ItemId(1))).unwrap();
    s.update();
    request_focus(s.world(), h.field);
    s.update();
    // Select all through the canonical text interpreter then replace.
    s.world().resource_mut::<Input>().unwrap().keys = vec![KeyEvent::character(
        'a',
        Modifiers {
            super_key: cfg!(target_os = "macos"),
            ctrl: !cfg!(target_os = "macos"),
            ..Default::default()
        },
    )];
    s.update();
    type_text(&mut s, "be");
    s.update();
    assert_eq!(h.selected(s.app.world()), Some(ItemId(1)));
    // Fuzzy subsequence matching also finds b…e in the disabled Unavailable.
    assert_eq!(VirtualViewHandle { root: h.list }.len(s.app.world()), 2);
    assert_eq!(
        VirtualViewHandle { root: h.list }.active(s.app.world()),
        Some(ItemId(3))
    );
    assert_eq!(
        VirtualViewHandle { root: h.list }.selected(s.app.world()),
        None
    );
    press(&mut s, NamedKey::Escape);
    assert_eq!(h.text(s.app.world()).as_deref(), Some("Alpha"));
    assert!(s.app.world().has::<Hidden>(h.popup));
    let next = s.world().spawn((
        Layout {
            width: Size::Px(90.),
            height: Size::Px(30.),
            ..Layout::column()
        },
        Focusable,
        Button::new("next"),
    ));
    set_parent(s.world(), next, root);
    s.update();
    h.open(s.world());
    press(&mut s, NamedKey::Tab);
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(next)
    );
    assert_eq!(h.selected(s.app.world()), Some(ItemId(1)));
    assert!(s.app.world().has::<Hidden>(h.popup));
}
#[test]
fn combo_pointer_click_commits_even_reselecting_same_row_and_never_disabled() {
    let (mut s, root) = setup();
    let h = combo(&mut s, root);
    s.update();
    request_focus(s.world(), h.field);
    s.update();
    let view = VirtualViewHandle { root: h.list };
    let row = view.row(s.app.world(), ItemId(2)).unwrap().root;
    let p = center(&s, row);
    click(&mut s, p);
    assert_eq!(h.selected(s.app.world()), None);
    let row = view.row(s.app.world(), ItemId(3)).unwrap().root;
    let p = center(&s, row);
    click(&mut s, p);
    assert_eq!(h.selected(s.app.world()), Some(ItemId(3)));
    h.open(s.world());
    s.update();
    let row = view.row(s.app.world(), ItemId(3)).unwrap().root;
    let p = center(&s, row);
    click(&mut s, p);
    s.update();
    assert_eq!(events::<ComboBoxChanged>(s.app.world()).len(), 1);
    assert!(s.app.world().has::<Hidden>(h.popup));
}
#[test]
fn combo_ime_does_not_navigate_commit_or_cancel_and_destroy_has_no_detached_leaks() {
    let (mut s, root) = setup();
    let h = combo(&mut s, root);
    s.update();
    request_focus(s.world(), h.field);
    s.update();
    let active = VirtualViewHandle { root: h.list }.active(s.app.world());
    for key in [NamedKey::Enter, NamedKey::ArrowDown, NamedKey::Escape] {
        let i = s.world().resource_mut::<Input>().unwrap();
        i.ime_enabled = true;
        i.ime_preedit = "に".into();
        i.keys = vec![KeyEvent::named(key, Modifiers::default())];
        s.update();
        assert_eq!(h.selected(s.app.world()), None);
        assert_eq!(
            VirtualViewHandle { root: h.list }.active(s.app.world()),
            active
        );
        assert!(!s.app.world().has::<Hidden>(h.popup));
    }
    h.destroy(s.world()).unwrap();
    s.update();
    assert!(!s.app.world().is_alive(h.popup));
    assert!(!s.app.world().is_alive(h.field));
}
#[test]
fn combo_enter_without_a_match_lets_the_field_submit_free_text() {
    let (mut s, root) = setup();
    let h = combo(&mut s, root);
    s.update();
    request_focus(s.world(), h.field);
    s.update();
    type_text(&mut s, "zzz");
    s.update();
    assert!(!s.app.world().has::<Hidden>(h.popup));
    assert_eq!(
        VirtualViewHandle { root: h.list }.active(s.app.world()),
        None
    );
    press(&mut s, NamedKey::Enter);
    let submitted = events::<Submitted>(s.app.world())
        .iter()
        .any(|e| e.entity == h.field && e.text == "zzz");
    assert!(submitted, "the field hears Enter");
    assert!(s.app.world().has::<Hidden>(h.popup));
    assert_eq!(h.selected(s.app.world()), None);
    assert_eq!(h.text(s.app.world()).as_deref(), Some("zzz"));
    s.update();
    assert!(events::<ComboBoxChanged>(s.app.world()).is_empty());
}
#[test]
fn combo_note_replaces_the_hint_and_invalid_takes_the_danger_stroke() {
    let (mut s, root) = setup();
    let h = combo(&mut s, root);
    s.update();
    let hint = access_details(s.app.world(), h.field).description;
    assert!(hint.starts_with("Type to filter"), "{hint}");
    h.set_description(s.world(), "Pick where it runs").unwrap();
    s.update();
    // Opening re-projects the palette; the note stays.
    request_focus(s.world(), h.field);
    s.update();
    assert_eq!(
        access_details(s.app.world(), h.field).description,
        "Pick where it runs"
    );
    // A keyboard focus ring wins while focused; away from it, the danger stroke.
    s.world().insert(h.field, Invalid);
    request_focus(s.world(), root);
    s.update();
    let danger = UiTheme::default().color(Token::DangerStroke);
    assert_eq!(s.app.world().get::<Border>(h.field).unwrap().color, danger);
    h.set_description(s.world(), "").unwrap();
    s.update();
    assert_eq!(access_details(s.app.world(), h.field).description, hint);
}
#[test]
fn combo_disabled_by_its_owner_greys_its_text() {
    let (mut s, root) = setup();
    let h = combo(&mut s, root);
    s.update();
    let fg = |s: &Sim| s.app.world().get::<UiStyle>(h.field).unwrap().foreground;
    assert_eq!(fg(&s), None);
    s.world().insert(h.root, ControlDisabled);
    s.update();
    assert_eq!(fg(&s), Some(Token::Disabled.into()));
    assert!(!access_details(s.app.world(), h.field).focus);
}
fn anchor(s: &mut Sim, root: Entity) -> Entity {
    let e = s.world().spawn((
        Layout {
            width: Size::Px(140.),
            height: Size::Px(32.),
            ..Layout::column()
        },
        Focusable,
        Button::new("preview"),
    ));
    set_parent(s.world(), e, root);
    e
}
fn preview(s: &mut Sim, a: Entity) -> HoverCardHandle {
    let h = HoverCard::new(s.world(), a, "Details").unwrap();
    let e = s.world().spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(80.),
            ..Layout::column()
        },
        Label::new("Rich preview"),
    ));
    set_parent(s.world(), e, h.root);
    h
}
#[test]
fn hover_debounces_crosses_gap_and_never_steals_focus() {
    let (mut s, root) = setup();
    let a = anchor(&mut s, root);
    let h = preview(&mut s, a);
    s.update();
    request_focus(s.world(), root);
    let p = center(&s, a);
    point(&mut s, p);
    s.advance(Duration::from_millis(249));
    s.update();
    assert!(s.app.world().has::<Hidden>(h.root));
    s.advance(Duration::from_millis(1));
    s.update();
    assert!(!s.app.world().has::<Hidden>(h.root));
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(root)
    );
    let r = *s.app.world().get::<Rect>(h.root).unwrap();
    point(&mut s, [r.x + 2., r.y - 2.]);
    s.advance(Duration::from_millis(100));
    s.update();
    point(&mut s, [r.x + 20., r.y + 20.]);
    s.advance(Duration::from_millis(200));
    s.update();
    assert!(!s.app.world().has::<Hidden>(h.root));
    point(&mut s, [600., 420.]);
    s.advance(Duration::from_millis(180));
    s.update();
    assert!(s.app.world().has::<Hidden>(h.root));
}
#[test]
fn hover_keyboard_escape_suppression_viewport_and_anchor_lifetime() {
    let (mut s, root) = setup();
    let a = anchor(&mut s, root);
    let h = preview(&mut s, a);
    s.update();
    request_focus(s.world(), a);
    s.update();
    assert!(!s.app.world().has::<Hidden>(h.root));
    assert_eq!(s.app.world().resource::<Focus>().unwrap().entity, Some(a));
    let r = *s.app.world().get::<Rect>(h.root).unwrap();
    assert!(r.x >= 0. && r.y >= 0. && r.x + r.w <= 640. && r.y + r.h <= 480.);
    assert!(access_tree(s.app.world())
        .nodes
        .iter()
        .any(|n| n.name == "Details"));
    press(&mut s, NamedKey::Escape);
    assert!(s.app.world().has::<Hidden>(h.root));
    s.update();
    assert!(s.app.world().has::<Hidden>(h.root));
    request_focus(s.world(), root);
    s.update();
    request_focus(s.world(), a);
    s.update();
    assert!(!s.app.world().has::<Hidden>(h.root));
    despawn(s.world(), a);
    s.update();
    assert!(!s.app.world().is_alive(h.root));
}
#[test]
fn toast_bound_expiry_explicit_dismiss_focus_and_live_semantics() {
    let (mut s, root) = setup();
    request_focus(s.world(), root);
    let stack = ToastStack::new(s.world(), root, 2).unwrap();
    let a = stack
        .push(s.world(), "Saved", Some(Duration::from_secs(1)))
        .unwrap();
    let b = stack.push(s.world(), "Persistent", None).unwrap();
    assert!(stack.push(s.world(), "Overflow", None).is_err());
    s.update();
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(root)
    );
    assert!(!s.app.world().has::<Modal>(stack.root));
    assert_eq!(node(s.app.world(), a.root).role, AccessRole::Status);
    assert_eq!(
        s.app.world().get::<LiveRegion>(a.root).unwrap().0,
        LivePoliteness::Polite
    );
    s.advance(Duration::from_secs(1));
    s.update();
    assert!(!s.app.world().is_alive(a.root));
    assert!(s.app.world().is_alive(b.root));
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(root)
    );
    assert_eq!(
        try_activate(s.world(), b.dismiss),
        ActivationResult::Accepted
    );
    assert!(!s.app.world().is_alive(b.root));
    assert!(s.app.world().has::<Hidden>(stack.root));
}
#[test]
fn toast_expiry_waits_for_focus_and_timers_die_with_anchor() {
    let (mut s, root) = setup();
    let stack = ToastStack::new(s.world(), root, 1).unwrap();
    let h = stack
        .push(s.world(), "Focused", Some(Duration::from_millis(100)))
        .unwrap();
    s.update();
    request_focus(s.world(), h.dismiss);
    s.advance(Duration::from_millis(100));
    s.update();
    assert!(s.app.world().is_alive(h.root));
    request_focus(s.world(), root);
    s.advance(Duration::from_millis(500));
    s.update();
    assert!(!s.app.world().is_alive(h.root));
    let h = stack
        .push(s.world(), "Retired", Some(Duration::from_secs(1)))
        .unwrap();
    despawn(s.world(), root);
    s.update();
    s.advance(Duration::from_secs(2));
    s.update();
    assert!(!s.app.world().is_alive(stack.root));
    assert!(!s.app.world().is_alive(h.root));
}
#[test]
fn combo_remount_is_atomic_and_pointer_reopens_after_escape() {
    let (mut s, root) = setup();
    let h = combo(&mut s, root);
    s.update();
    request_focus(s.world(), h.field);
    s.update();
    press(&mut s, NamedKey::Escape);
    let p = center(&s, h.field);
    click(&mut s, p);
    assert!(!s.app.world().has::<Hidden>(h.popup));
    h.set_selected(s.world(), Some(ItemId(1))).unwrap();
    let count = s.app.world().entities_with::<Layout>().len();
    let invalid = [
        ComboOption::new(1, "Duplicate"),
        ComboOption::new(1, "Duplicate"),
    ];
    assert!(ComboBox::mount(
        s.world(),
        root,
        UiId(10),
        PaletteProps::new("Updated"),
        &invalid
    )
    .is_err());
    assert_eq!(s.app.world().entities_with::<Layout>().len(), count);
    assert_eq!(h.selected(s.app.world()), Some(ItemId(1)));
    let mut props = PaletteProps::new("Updated");
    props.width = 310.;
    assert_eq!(
        ComboBox::mount(
            s.world(),
            root,
            UiId(10),
            props,
            &[ComboOption::new(1, "Alpha"), ComboOption::new(3, "Beta")]
        )
        .unwrap(),
        h
    );
    s.update();
    assert_eq!(h.selected(s.app.world()), Some(ItemId(1)));
    assert_eq!(s.app.world().get::<Rect>(h.root).unwrap().w, 310.);
    assert!(
        !s.app
            .world()
            .get::<rndr_ui::collections::VirtualListPolicy>(h.list)
            .unwrap()
            .selection_follows_navigation
    );
}
#[test]
fn combo_rejects_repeat_release_synthetic_and_modified_commits_and_keeps_ime_tab() {
    let (mut s, root) = setup();
    let h = combo(&mut s, root);
    s.update();
    request_focus(s.world(), h.field);
    s.update();
    for mode in 0..4 {
        let mut key = KeyEvent::named(NamedKey::Enter, Modifiers::default());
        match mode {
            0 => key.repeat = true,
            1 => key.released = true,
            2 => key.synthetic = true,
            _ => key.modifiers.alt = true,
        }
        s.world().resource_mut::<Input>().unwrap().keys = vec![key];
        s.update();
        assert_eq!(h.selected(s.app.world()), None);
    }
    let input = s.world().resource_mut::<Input>().unwrap();
    input.ime_enabled = true;
    input.ime_preedit = "候補".into();
    input.keys = vec![KeyEvent::named(NamedKey::Tab, Modifiers::default())];
    s.update();
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(h.field)
    );
    assert!(!s.app.world().has::<Hidden>(h.popup));
}
#[test]
fn passive_components_do_not_replace_an_active_popup_and_retire_with_owner() {
    let (mut s, root) = setup();
    let a = anchor(&mut s, root);
    let h = combo(&mut s, root);
    let hover = preview(&mut s, a);
    let stack = ToastStack::new(s.world(), root, 2).unwrap();
    let toast = stack.push(s.world(), "Background", None).unwrap();
    s.update();
    let unrelated = s.world().spawn((
        Layout {
            width: Size::Px(60.),
            height: Size::Px(28.),
            ..Layout::column()
        },
        Focusable,
        Button::new("unrelated"),
    ));
    let dialog = Dialog::new(s.world(), unrelated, "Active dialog").unwrap();
    dialog.open(s.world(), None).unwrap();
    s.update();
    assert!(dialog.is_open(s.app.world()));
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(dialog.root)
    );
    assert!(!h.open(s.world()));
    s.update();
    assert!(dialog.is_open(s.app.world()));
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(dialog.root)
    );
    // Retire the passive owner while another scope is still active. Core popup
    // preparation cannot be the sole cleanup path for detached passive surfaces.
    despawn(s.world(), h.root);
    despawn(s.world(), a);
    despawn(s.world(), root);
    s.update();
    assert!(!s.app.world().is_alive(h.popup));
    assert!(!s.app.world().is_alive(hover.root));
    assert!(!s.app.world().is_alive(stack.root));
    assert!(!s.app.world().is_alive(toast.root));
    assert!(dialog.is_open(s.app.world()));
}
#[test]
fn hover_cancels_pending_open_on_escape_and_does_not_discover_occluded_anchor() {
    let (mut s, root) = setup();
    let a = anchor(&mut s, root);
    let h = preview(&mut s, a);
    s.update();
    let p = center(&s, a);
    point(&mut s, p);
    press(&mut s, NamedKey::Escape);
    s.advance(Duration::from_secs(1));
    s.update();
    assert!(s.app.world().has::<Hidden>(h.root));
    point(&mut s, [600., 400.]);
    s.update();
    let cover = s.world().spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Layer(20),
    ));
    s.update();
    point(&mut s, p);
    s.advance(Duration::from_secs(1));
    s.update();
    assert!(s.app.world().has::<Hidden>(h.root));
    despawn(s.world(), cover);
    point(&mut s, [600., 400.]);
    request_focus(s.world(), a);
    s.update();
    assert!(!s.app.world().has::<Hidden>(h.root));
    assert!(s
        .app
        .world()
        .get::<DescribedBy>(a)
        .unwrap()
        .0
        .contains(&h.root));
    h.destroy(s.world()).unwrap();
    assert!(!s
        .app
        .world()
        .get::<DescribedBy>(a)
        .unwrap()
        .0
        .contains(&h.root));
}
#[test]
fn toast_pointer_pause_dismiss_focus_return_and_narrow_viewport() {
    let (mut s, root) = setup();
    let a = anchor(&mut s, root);
    s.update();
    request_focus(s.world(), a);
    let stack = ToastStack::new(s.world(), root, 3).unwrap();
    let h = stack
        .push(s.world(), "Keep reading", Some(Duration::from_millis(100)))
        .unwrap();
    s.update();
    let p = center(&s, h.root);
    point(&mut s, p);
    s.advance(Duration::from_millis(100));
    s.update();
    assert!(s.app.world().is_alive(h.root));
    press(&mut s, NamedKey::Tab);
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(h.dismiss)
    );
    assert!(s.app.world().has::<Border>(h.dismiss));
    assert_eq!(
        try_activate(s.world(), h.dismiss),
        ActivationResult::Accepted
    );
    assert_eq!(s.app.world().resource::<Focus>().unwrap().entity, Some(a));
    s.world().insert_resource(Viewport::new(210., 150.));
    for _ in 0..3 {
        stack
            .push(
                s.world(),
                "Narrow viewport retains scrollable notifications",
                None,
            )
            .unwrap();
    }
    s.update();
    s.update();
    let r = *s.app.world().get::<Rect>(stack.root).unwrap();
    assert!(r.x >= 0. && r.y >= 0. && r.x + r.w <= 210. && r.y + r.h <= 150.);
    assert!(s.app.world().has::<Scroll>(stack.root));
    s.world().insert(root, Hidden);
    s.update();
    assert!(s.app.world().has::<Hidden>(stack.root));
    s.world().remove::<Hidden>(root);
    s.update();
    assert!(!s.app.world().has::<Hidden>(stack.root));
}

#[test]
fn combo_escape_and_tab_inside_dialog_keep_enclosing_scope_until_second_escape() {
    let (mut s, root) = setup();
    let a = anchor(&mut s, root);
    s.update();
    let dialog = Dialog::new(s.world(), a, "Choose environment").unwrap();
    dialog.open(s.world(), None).unwrap();
    let h = combo(&mut s, dialog.root);
    let next = anchor(&mut s, dialog.root);
    s.update();
    request_focus(s.world(), h.field);
    s.update();
    assert!(!s.app.world().has::<Hidden>(h.popup));
    press(&mut s, NamedKey::Escape);
    assert!(s.app.world().has::<Hidden>(h.popup));
    assert!(dialog.is_open(s.app.world()));
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(h.field)
    );
    let access = s.app.world().get::<SelectionAccess>(h.field).unwrap();
    assert_eq!(access.expanded, Some(false));
    assert_eq!(access.controls, None);
    assert_eq!(access.active_descendant, None);
    h.open(s.world());
    press(&mut s, NamedKey::Tab);
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(next)
    );
    assert!(dialog.is_open(s.app.world()));
    request_focus(s.world(), h.field);
    s.update();
    press(&mut s, NamedKey::Escape);
    press(&mut s, NamedKey::Escape);
    assert!(!dialog.is_open(s.app.world()));
    assert_eq!(s.app.world().resource::<Focus>().unwrap().entity, Some(a));
}

#[test]
fn hover_consumes_only_its_escape_edge_not_the_next_dialog_escape_in_the_batch() {
    let (mut s, root) = setup();
    let a = anchor(&mut s, root);
    s.update();
    let dialog = Dialog::new(s.world(), a, "Details dialog").unwrap();
    dialog.open(s.world(), None).unwrap();
    let trigger = anchor(&mut s, dialog.root);
    let card = preview(&mut s, trigger);
    s.update();
    request_focus(s.world(), trigger);
    s.update();
    assert!(!s.app.world().has::<Hidden>(card.root));
    s.world().resource_mut::<Input>().unwrap().keys = vec![
        KeyEvent::named(NamedKey::Escape, Modifiers::default()),
        KeyEvent::named(NamedKey::Escape, Modifiers::default()),
    ];
    s.update();
    assert!(s.app.world().has::<Hidden>(card.root));
    assert!(!dialog.is_open(s.app.world()));
    assert_eq!(s.app.world().resource::<Focus>().unwrap().entity, Some(a));
}

#[test]
fn hover_rich_text_paints_after_debounce_and_inherited_reveal_settle() {
    let (mut s, root) = setup();
    let a = anchor(&mut s, root);
    let card = HoverCard::new(s.world(), a, "Rich details").unwrap();
    let title = rndr_ui::text(
        s.world(),
        card.root,
        "Rich preview title",
        Typography::Heading,
    )
    .unwrap();
    let body = rndr_ui::text(
        s.world(),
        card.root,
        "The preview keeps ordinary themed rich content.",
        Typography::Label,
    )
    .unwrap();
    s.update();
    let p = center(&s, a);
    point(&mut s, p);
    s.advance(Duration::from_millis(250));
    s.update();
    assert!(!s.app.world().has::<Hidden>(card.root));
    // Visibility and full opacity are different: AnchoredPopup owns reveal.
    s.advance(Duration::from_millis(250));
    s.update();
    s.update();
    assert!(s
        .app
        .world()
        .get::<Opacity>(card.root)
        .is_none_or(|o| o.alpha() >= 0.999));
    for label in [title, body] {
        let (glyphs, _) = rndr_paint::paint_subtree(s.app.world(), label);
        assert!(glyphs.len() > 5, "revealed rich text must project glyphs");
    }
}

#[test]
fn combo_enabled_ime_without_composition_keeps_tab_and_escape() {
    let (mut s, root) = setup();
    let h = combo(&mut s, root);
    h.set_selected(s.world(), Some(ItemId(1))).unwrap();
    let next = anchor(&mut s, root);
    s.update();
    request_focus(s.world(), h.field);
    s.update();
    // An enabled input method alone is not a composition.
    s.world().resource_mut::<Input>().unwrap().ime_enabled = true;
    h.open(s.world());
    press(&mut s, NamedKey::Escape);
    assert!(s.app.world().has::<Hidden>(h.popup), "Escape closes");
    h.open(s.world());
    press(&mut s, NamedKey::Tab);
    assert_eq!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(next)
    );
    assert!(s.app.world().has::<Hidden>(h.popup));
    assert_eq!(h.selected(s.app.world()), Some(ItemId(1)));
}

#[test]
fn combo_shift_escape_closes_its_list_before_the_dialog() {
    let (mut s, root) = setup();
    let a = anchor(&mut s, root);
    s.update();
    let dialog = Dialog::new(s.world(), a, "Choose environment").unwrap();
    dialog.open(s.world(), None).unwrap();
    let h = combo(&mut s, dialog.root);
    s.update();
    request_focus(s.world(), h.field);
    s.update();
    assert!(!s.app.world().has::<Hidden>(h.popup));
    s.world().resource_mut::<Input>().unwrap().keys = vec![KeyEvent::named(
        NamedKey::Escape,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    )];
    s.update();
    assert!(s.app.world().has::<Hidden>(h.popup));
    assert!(dialog.is_open(s.app.world()));
}

#[test]
fn combo_tab_inside_a_non_cycling_popup_runs_its_dismissal() {
    let (mut s, root) = setup();
    let a = anchor(&mut s, root);
    s.update();
    // A popup without PopupTabCycle (a menu-like scope): Tab dismisses it.
    let scope = s.world().spawn((
        Layout {
            width: Size::Px(320.),
            ..Layout::column()
        },
        Hidden,
        Focusable,
        TabStop(false),
    ));
    s.world().insert(
        scope,
        AnchoredPopup {
            anchor: a,
            max_height: 400.,
            closed: |_, _| {},
        },
    );
    let h = combo(&mut s, scope);
    s.update();
    assert!(open_popup(s.world(), scope));
    request_focus(s.world(), h.field);
    s.update();
    h.open(s.world());
    s.update();
    assert!(!s.app.world().has::<Hidden>(scope) && !s.app.world().has::<Hidden>(h.popup));
    press(&mut s, NamedKey::Tab);
    assert!(s.app.world().has::<Hidden>(h.popup));
    assert!(
        s.app.world().has::<Hidden>(scope),
        "Tab dismisses the scope"
    );
    assert_ne!(
        s.app.world().resource::<Focus>().unwrap().entity,
        Some(h.field)
    );
}
#[test]
fn toasts_end_12_points_from_the_right_and_16_from_the_bottom_with_shadow_room() {
    let (mut s, root) = setup();
    let stack = ToastStack::new(s.world(), root, 2).unwrap();
    let t = stack.push(s.world(), "Saved", None).unwrap();
    for _ in 0..3 {
        s.update();
    }
    let toast = *s.app.world().get::<Rect>(t.root).unwrap();
    let outer = *s.app.world().get::<Rect>(stack.root).unwrap();
    eprintln!("toast {toast:?} stack {outer:?}");
    assert!((toast.x + toast.w - (640. - 12.)).abs() < 0.5, "{toast:?}");
    assert!((toast.y + toast.h - (480. - 16.)).abs() < 2.5, "{toast:?}");
    assert!(toast.x - outer.x >= 11.5 && outer.x + outer.w - (toast.x + toast.w) >= 11.5);
}
#[test]
fn a_press_on_the_toast_stacks_clear_margin_reaches_the_app() {
    let (mut s, root) = setup();
    let stack = ToastStack::new(s.world(), root, 2).unwrap();
    let t = stack.push(s.world(), "Saved", None).unwrap();
    for _ in 0..3 {
        s.update();
    }
    let toast = *s.app.world().get::<Rect>(t.root).unwrap();
    let outer = *s.app.world().get::<Rect>(stack.root).unwrap();
    // Just above the toast, inside the stack's margin.
    let margin = hit_test(s.app.world(), toast.x + 20., outer.y + 4.);
    assert_ne!(margin, Some(stack.root));
    // On the toast itself, the toast still takes it.
    let on = hit_test(s.app.world(), toast.x + 20., toast.y + toast.h * 0.5).unwrap();
    let mut at = Some(on);
    let mut inside = false;
    while let Some(e) = at {
        inside |= e == t.root;
        at = s.app.world().get::<Parent>(e).map(|p| p.entity);
    }
    assert!(inside, "a press on the toast lands in it");
}
