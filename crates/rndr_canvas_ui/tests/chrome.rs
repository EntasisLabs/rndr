//! Floating chrome: tools, swatches, glided zoom, pinch, and the context
//! menu, driven through a full app.
use std::sync::Arc;
use std::time::Duration;

use rndr_canvas::*;
use rndr_canvas_ui::chrome;
use rndr_canvas_ui::editor::{CanvasEditor, Tool};
use rndr_canvas_ui::view::{self, CanvasView};
use rndr_core::{
    access_id, access_tree, send, set_parent, take_action_intents, try_activate, AccessRole,
    Entity, Gesture, GesturePhase, Input, Layout, Pointer, Schedule, SecondaryPress, Sim, Size,
    SurfaceSlot, Viewport, World,
};
use rndr_ui::UiPlugin;

fn board() -> Scene {
    let note = Node::new(
        "note",
        Content::Shape {
            shape: ShapeKind::Rectangle,
            fill: "#ffd166".into(),
            stroke: "#1e1e1e".into(),
            stroke_width: 2.0,
            line: None,
        },
        Transform {
            x: 100.0,
            y: 100.0,
            width: 120.0,
            height: 80.0,
            rotation: 0.0,
        },
    );
    Scene {
        nodes: vec![note],
        ..Scene::default()
    }
}

fn sim() -> (Sim, Entity) {
    let store = Arc::new(MemoryStore::new());
    store
        .create(CreateRequest {
            id: "board".into(),
            title: "Board".into(),
            scene: board(),
        })
        .unwrap();
    let mut sim = Sim::new();
    sim.app.add_plugin(UiPlugin);
    sim.world().insert_resource(Viewport::new(1000.0, 700.0));
    let world = sim.world();
    let stage = world.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    let slot = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        SurfaceSlot { id: 1 },
    ));
    set_parent(world, slot, stage);
    let editor = CanvasEditor::open(store, "board").unwrap();
    view::install(world, CanvasView::new(editor, 1));
    chrome::mount(world, stage);
    sim.app.add_system_front(Schedule::Input, view::take_wheel);
    sim.app.add_system(Schedule::Update, |world: &mut World| {
        for request in take_action_intents(world) {
            chrome::dispatch(world, &request);
        }
        chrome::drive(world);
        view::update(world);
        chrome::refresh(world);
    });
    sim.update();
    sim.update();
    (sim, slot)
}

fn run(sim: &mut Sim, frames: usize) {
    for _ in 0..frames {
        sim.advance(Duration::from_millis(16));
        sim.update();
    }
}

fn named(sim: &mut Sim, name: &str, role: AccessRole) -> Entity {
    let id = access_tree(sim.world())
        .nodes
        .into_iter()
        .find(|n| n.name == name && n.role == role)
        .unwrap_or_else(|| panic!("no {role:?} named {name}"))
        .id;
    sim.world()
        .entities_with::<Layout>()
        .into_iter()
        .find(|e| access_id(*e) == id)
        .expect("entity")
}

fn view(sim: &mut Sim) -> &CanvasView {
    sim.world().resource::<CanvasView>().unwrap()
}

#[test]
fn the_dock_picks_tools_and_shows_the_active_one() {
    let (mut s, _) = sim();
    assert!(view(&mut s).grid, "the dot grid is on");
    let rect = named(&mut s, "Rectangle (R)", AccessRole::Button);
    try_activate(s.world(), rect);
    run(&mut s, 2);
    assert_eq!(view(&mut s).editor.tool(), Tool::Rectangle);
    let selected = s.world().get::<rndr_core::SelectedState>(rect).unwrap().0;
    assert!(selected, "the active tool is marked");
}

#[test]
fn a_swatch_recolours_the_selection() {
    let (mut s, _) = sim();
    s.world()
        .resource_mut::<CanvasView>()
        .unwrap()
        .editor
        .select(&["note".into()]);
    run(&mut s, 2);
    let red = named(&mut s, "Red", AccessRole::Button);
    try_activate(s.world(), red);
    run(&mut s, 2);
    let nodes = view(&mut s).editor.nodes();
    match &nodes[0].content {
        Content::Shape { stroke, .. } => assert_eq!(stroke, "#e03131"),
        other => panic!("{other:?}"),
    }
    let red = named(&mut s, "Red", AccessRole::Button);
    assert!(s.world().get::<rndr_core::SelectedState>(red).unwrap().0);
}

#[test]
fn zoom_buttons_glide_the_camera() {
    let (mut s, _) = sim();
    let zoom_in = named(&mut s, "Zoom in", AccessRole::Button);
    try_activate(s.world(), zoom_in);
    run(&mut s, 2);
    let mid = view(&mut s).editor.camera.zoom;
    assert!(mid > 1.0 && mid < 1.25, "on its way: {mid}");
    assert!(view(&mut s).gliding());
    run(&mut s, 30);
    assert!((view(&mut s).editor.camera.zoom - 1.25).abs() < 1e-6);
    assert!(!view(&mut s).gliding());
    let reset = named(&mut s, "Reset zoom to 100%", AccessRole::Button);
    try_activate(s.world(), reset);
    run(&mut s, 30);
    assert!((view(&mut s).editor.camera.zoom - 1.0).abs() < 1e-6);
}

#[test]
fn a_pinch_over_the_canvas_zooms_about_the_pointer() {
    let (mut s, _) = sim();
    s.world().resource_mut::<Input>().unwrap().pointer = Pointer {
        position: [400.0, 300.0],
        ..Pointer::default()
    };
    let before = view(&mut s).editor.camera;
    let under = before.view_to_scene(Vec2::new(400.0, 300.0));
    send(
        s.world(),
        Gesture {
            phase: GesturePhase::Changed,
            pinch: 1.5,
            rotation: 0.0,
            pan: [0.0, 0.0],
        },
    );
    s.update();
    let after = view(&mut s).editor.camera;
    assert!((after.zoom - before.zoom * 1.5).abs() < 1e-6);
    let still = after.scene_to_view(under);
    assert!((still.x - 400.0).abs() < 1e-3 && (still.y - 300.0).abs() < 1e-3);
}

#[test]
fn a_secondary_click_selects_and_offers_actions() {
    let (mut s, slot) = sim();
    // The note is at 100..220 scene; the camera starts at the origin.
    send(
        s.world(),
        SecondaryPress {
            entity: slot,
            at: [150.0, 130.0],
            keyboard: false,
        },
    );
    s.update();
    assert_eq!(view(&mut s).editor.selection(), &["note".to_string()]);
    run(&mut s, 2);
    // Pick Duplicate from the open menu, not the style panel's button.
    let ids: Vec<u64> = access_tree(s.world())
        .nodes
        .into_iter()
        .filter(|n| n.name == "Duplicate")
        .map(|n| n.id)
        .collect();
    let duplicate = s
        .world()
        .entities_with::<Layout>()
        .into_iter()
        .find(|e| {
            ids.contains(&access_id(*e))
                && rndr_core::ancestor_with::<rndr_core::AnchoredPopup>(s.app.world(), *e).is_some()
        })
        .expect("menu item");
    try_activate(s.world(), duplicate);
    run(&mut s, 3);
    assert_eq!(view(&mut s).editor.nodes().len(), 2, "duplicated");
}

#[test]
fn more_shapes_opens_a_menu_and_the_button_shows_the_pick() {
    let (mut s, _) = sim();
    for hidden in ["Triangle (G)", "Star (S)"] {
        assert!(
            !access_tree(s.world())
                .nodes
                .iter()
                .any(|n| n.name == hidden),
            "{hidden} has no dock button of its own"
        );
    }
    let more = named(&mut s, "More shapes", AccessRole::Button);
    try_activate(s.world(), more);
    run(&mut s, 3);
    let ids: Vec<u64> = access_tree(s.world())
        .nodes
        .into_iter()
        .filter(|n| n.name == "Star")
        .map(|n| n.id)
        .collect();
    let star = s
        .world()
        .entities_with::<Layout>()
        .into_iter()
        .find(|e| {
            ids.contains(&access_id(*e))
                && rndr_core::ancestor_with::<rndr_core::AnchoredPopup>(s.app.world(), *e).is_some()
        })
        .expect("Star in the menu");
    try_activate(s.world(), star);
    run(&mut s, 3);
    assert_eq!(view(&mut s).editor.tool(), Tool::Star);
    // The dock button now stands for the star, and is marked active.
    let button = named(&mut s, "Star", AccessRole::Button);
    assert!(s.world().get::<rndr_core::SelectedState>(button).unwrap().0);
}

fn shortcut(sim: &mut Sim, c: char) {
    let mods = rndr_core::Modifiers {
        ctrl: true,
        super_key: true,
        ..rndr_core::Modifiers::new()
    };
    sim.world().resource_mut::<rndr_core::Input>().unwrap().keys =
        vec![rndr_core::KeyEvent::character(c, mods)];
    sim.update();
}

#[test]
fn shortcuts_copy_and_paste_through_the_app_clipboard() {
    let (mut s, _) = sim();
    s.world()
        .resource_mut::<CanvasView>()
        .unwrap()
        .editor
        .select(&["note".into()]);
    shortcut(&mut s, 'c');
    let clip = s
        .world()
        .resource::<rndr_core::Clipboard>()
        .unwrap()
        .clone();
    assert!(clip.dirty, "the runner will push it to the system");
    assert!(rndr_canvas::clipboard::parse(&clip.text).is_some());
    shortcut(&mut s, 'v');
    assert_eq!(view(&mut s).editor.nodes().len(), 2, "pasted");
    // Text copied elsewhere pastes as a text node.
    s.world()
        .resource_mut::<rndr_core::Clipboard>()
        .unwrap()
        .text = "from elsewhere".into();
    shortcut(&mut s, 'v');
    let nodes = view(&mut s).editor.nodes();
    assert!(nodes.iter().any(|n| matches!(
        &n.content,
        Content::Text { text, .. } if text == "from elsewhere"
    )));
    // Cut through the context menu's action.
    chrome::run(s.world(), chrome::ChromeAction::Cut);
    assert_eq!(view(&mut s).editor.nodes().len(), 2);
}

#[test]
fn the_minimap_is_on_with_the_chrome_and_its_button_hides_it() {
    let (mut s, _) = sim();
    assert!(view(&mut s).minimap);
    let button = named(&mut s, "Minimap", AccessRole::Button);
    assert!(s.world().get::<rndr_core::SelectedState>(button).unwrap().0);
    try_activate(s.world(), button);
    run(&mut s, 2);
    assert!(!view(&mut s).minimap);
    let button = named(&mut s, "Minimap", AccessRole::Button);
    assert!(!s.world().get::<rndr_core::SelectedState>(button).unwrap().0);
}

fn menu_item(sim: &mut Sim, name: &str) -> Entity {
    let ids: Vec<u64> = access_tree(sim.world())
        .nodes
        .into_iter()
        .filter(|n| n.name == name)
        .map(|n| n.id)
        .collect();
    sim.world()
        .entities_with::<Layout>()
        .into_iter()
        .find(|e| {
            ids.contains(&access_id(*e))
                && rndr_core::ancestor_with::<rndr_core::AnchoredPopup>(sim.app.world(), *e)
                    .is_some()
        })
        .unwrap_or_else(|| panic!("{name} in the menu"))
}

#[test]
fn the_page_menu_adds_and_switches_pages() {
    let (mut s, _) = sim();
    let button = named(
        &mut s,
        "Page: Page 1. Open the page menu",
        AccessRole::Button,
    );
    try_activate(s.world(), button);
    run(&mut s, 3);
    let add = menu_item(&mut s, "New page");
    try_activate(s.world(), add);
    run(&mut s, 3);
    assert_eq!(view(&mut s).editor.pages().len(), 2);
    assert_eq!(view(&mut s).editor.page().unwrap().name, "Page 2");
    assert!(
        view(&mut s).editor.nodes().is_empty(),
        "the new page is empty"
    );
    let button = named(
        &mut s,
        "Page: Page 2. Open the page menu",
        AccessRole::Button,
    );
    try_activate(s.world(), button);
    run(&mut s, 3);
    let first = menu_item(&mut s, "Page 1");
    try_activate(s.world(), first);
    run(&mut s, 3);
    assert_eq!(view(&mut s).editor.page().unwrap().name, "Page 1");
    assert_eq!(
        view(&mut s).editor.nodes().len(),
        1,
        "the board's note is back"
    );
}

fn type_text(sim: &mut Sim, text: &str) {
    let input = sim.world().resource_mut::<rndr_core::Input>().unwrap();
    input.keys = text
        .chars()
        .map(|c| rndr_core::KeyEvent::character(c, rndr_core::Modifiers::new()))
        .collect();
    input.chars = text.into();
    sim.update();
}

fn press(sim: &mut Sim, key: rndr_core::NamedKey) {
    sim.world().resource_mut::<rndr_core::Input>().unwrap().keys =
        vec![rndr_core::KeyEvent::named(key, rndr_core::Modifiers::new())];
    sim.update();
}

fn open_page_menu(sim: &mut Sim) {
    let name = format!(
        "Page: {}. Open the page menu",
        view(sim)
            .editor
            .page()
            .map_or("Page 1".to_string(), |p| p.name.clone())
    );
    let button = named(sim, &name, AccessRole::Button);
    try_activate(sim.world(), button);
    run(sim, 3);
}

#[test]
fn a_page_is_renamed_in_a_field_without_the_board_taking_the_keys() {
    let (mut s, _) = sim();
    open_page_menu(&mut s);
    let rename = menu_item(&mut s, "Rename page…");
    try_activate(s.world(), rename);
    run(&mut s, 3);
    let field = named(&mut s, "Page name", AccessRole::TextInput);
    assert_eq!(
        s.world()
            .resource::<rndr_core::Focus>()
            .and_then(|f| f.entity),
        Some(field),
        "the name field has focus"
    );
    let tool = view(&mut s).editor.tool();
    // The old name is selected, so typing replaces it.
    type_text(&mut s, "Roadmap");
    assert_eq!(
        view(&mut s).editor.tool(),
        tool,
        "\"r\" did not pick a tool"
    );
    press(&mut s, rndr_core::NamedKey::Enter);
    run(&mut s, 2);
    assert_eq!(view(&mut s).editor.page().unwrap().name, "Roadmap");
    assert!(
        !access_tree(s.world())
            .nodes
            .iter()
            .any(|n| n.name == "Page name"),
        "the field closed"
    );
    // Escape leaves the name as it was.
    open_page_menu(&mut s);
    let rename = menu_item(&mut s, "Rename page…");
    try_activate(s.world(), rename);
    run(&mut s, 3);
    type_text(&mut s, "Nope");
    press(&mut s, rndr_core::NamedKey::Escape);
    run(&mut s, 2);
    assert_eq!(view(&mut s).editor.page().unwrap().name, "Roadmap");
}

#[test]
fn the_page_menu_moves_the_shown_page() {
    let (mut s, _) = sim();
    open_page_menu(&mut s);
    let add = menu_item(&mut s, "New page");
    try_activate(s.world(), add);
    run(&mut s, 3);
    let names = |s: &mut Sim| -> Vec<String> {
        view(s)
            .editor
            .pages()
            .iter()
            .map(|p| p.name.clone())
            .collect()
    };
    assert_eq!(names(&mut s), ["Page 1", "Page 2"]);
    open_page_menu(&mut s);
    let up = menu_item(&mut s, "Move page up");
    try_activate(s.world(), up);
    run(&mut s, 3);
    assert_eq!(names(&mut s), ["Page 2", "Page 1"]);
    assert_eq!(
        view(&mut s).editor.page().unwrap().name,
        "Page 2",
        "still shown"
    );
    open_page_menu(&mut s);
    let down = menu_item(&mut s, "Move page down");
    try_activate(s.world(), down);
    run(&mut s, 3);
    assert_eq!(names(&mut s), ["Page 1", "Page 2"]);
}
