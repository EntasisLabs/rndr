//! Headless projection: each v0 element mounts, updates in place, and reports bad props.

use rndr_core::{events, send, App, Children, Entity, Label, Layout, Material, Size, Viewport};
use rndr_ui::inputs::SliderChange;
use rndr_ui::selection::{SelectionChange, SelectionValue};
use rndr_ui::{SwitchChanged, SwitchHandle, UiPlugin};
use rndr_view::{
    drain_events, route_action_intent, slider_value, NodeTree, PayloadValue, ViewBindings, ViewNode,
};

fn world() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(Viewport::new(360.0, 280.0));
    let parent = app.world_mut().spawn((Layout {
        width: Size::Px(360.0),
        height: Size::Px(280.0),
        ..Layout::column()
    },));
    (app, parent)
}

fn paint(app: &mut App, parent: Entity, node: &dyn ViewNode) -> (ViewBindings, Entity) {
    let mut bindings = ViewBindings::new();
    let root = bindings
        .sync(app.world_mut(), parent, node)
        .unwrap_or_else(|err| panic!("{err}"));
    app.update();
    (bindings, root)
}

fn find_label(world: &rndr_core::World, entity: Entity) -> Option<String> {
    if let Some(label) = world.get::<Label>(entity) {
        return Some(label.text.clone());
    }
    for child in rndr_core::children_of(world, entity) {
        if let Some(text) = find_label(world, child) {
            return Some(text);
        }
    }
    None
}

fn leaf(kind: &str, key: &str) -> NodeTree {
    match kind {
        "Badge" => NodeTree::new(kind, key)
            .prop("label", "New")
            .prop("tone", "accent"),
        "Switch" => NodeTree::new(kind, key)
            .prop("label", "Power")
            .prop("value", true),
        "Checkbox" => NodeTree::new(kind, key)
            .prop("label", "Done")
            .prop("value", false),
        "Slider" => NodeTree::new(kind, key)
            .prop("label", "Level")
            .prop("value", 40.0),
        "ProgressBar" => NodeTree::new(kind, key)
            .prop("label", "Sync")
            .prop("value", 0.5),
        "ProgressRing" => NodeTree::new(kind, key)
            .prop("label", "Sync")
            .prop("value", 0.25)
            .prop("size", 32.0),
        "Spinner" => NodeTree::new(kind, key)
            .prop("label", "Working")
            .prop("size", 18.0),
        "Avatar" => NodeTree::new(kind, key)
            .prop("name", "Ada Lovelace")
            .prop("status", "online"),
        "Button" => NodeTree::new(kind, key)
            .prop("label", "Save")
            .prop("variant", "primary"),
        "Text" => NodeTree::new(kind, key)
            .prop("content", "Hello")
            .prop("role", "heading"),
        "Callout" => NodeTree::new(kind, key)
            .prop("title", "Saved")
            .prop("tone", "success"),
        "Surface" => NodeTree::new(kind, key).prop("surface", "content"),
        "Card" => NodeTree::new(kind, key).prop("title", "Notes"),
        "Glow" => NodeTree::new(kind, key).prop("color", "#3366FF"),
        other => panic!("no fixture for {other}"),
    }
}

#[test]
fn every_element_projects_and_updates_in_place() {
    let kinds = [
        "Card",
        "Surface",
        "Callout",
        "Badge",
        "Switch",
        "Checkbox",
        "Slider",
        "ProgressBar",
        "ProgressRing",
        "Spinner",
        "Avatar",
        "Button",
        "Text",
        "Glow",
    ];
    for kind in kinds {
        let (mut app, parent) = world();
        let node = leaf(kind, "item");
        let (mut bindings, root) = paint(&mut app, parent, &node);
        assert!(app.world().is_alive(root), "{kind}");
        let again = bindings
            .sync(app.world_mut(), parent, &node)
            .unwrap_or_else(|err| panic!("{kind}: {err}"));
        assert_eq!(again, root, "{kind} replaced its root on update");
    }
}

#[test]
fn glass_card_carries_material_and_elevation_and_keeps_its_child() {
    let (mut app, parent) = world();
    let node = NodeTree::new("Card", "card")
        .prop("title", "Reading")
        .prop("surface", "glass")
        .prop("elevation", 12.0)
        .child(
            NodeTree::new("Switch", "power")
                .prop("label", "Power")
                .prop("value", true),
        )
        .child(
            NodeTree::new("Slider", "level")
                .prop("label", "Level")
                .prop("value", 40.0),
        );
    let (mut bindings, root) = paint(&mut app, parent, &node);
    let card = bindings.get("card").unwrap();
    assert_eq!(card.root, root);
    assert!(
        app.world().get::<Material>(root).is_some(),
        "glass card should resolve Material::glass()"
    );
    assert_eq!(
        app.world()
            .get::<rndr_core::light::Elevation>(root)
            .map(|e| e.0),
        Some(12.0)
    );
    let switch = bindings.get("power").unwrap().root;
    let slider = bindings.get("level").unwrap().root;
    let slot_children = app
        .world()
        .get::<Children>(card.content)
        .map(|children| children.list.clone())
        .unwrap_or_default();
    assert!(slot_children.contains(&switch));
    assert!(slot_children.contains(&slider));
    assert!(SwitchHandle { root: switch }.checked(app.world()).unwrap());
    assert_eq!(slider_value(app.world(), slider), Some(40.0));

    let updated = NodeTree::new("Card", "card")
        .prop("title", "Reading")
        .prop("surface", "glass")
        .prop("elevation", 12.0)
        .child(
            NodeTree::new("Switch", "power")
                .prop("label", "Power")
                .prop("value", false),
        )
        .child(
            NodeTree::new("Slider", "level")
                .prop("label", "Level")
                .prop("value", 10.0),
        );
    let again = bindings.sync(app.world_mut(), parent, &updated).unwrap();
    app.update();
    assert_eq!(again, root);
    assert_eq!(bindings.get("power").unwrap().root, switch);
    assert_eq!(bindings.get("level").unwrap().root, slider);
    assert!(!SwitchHandle { root: switch }.checked(app.world()).unwrap());
    assert_eq!(slider_value(app.world(), slider), Some(10.0));
}

#[test]
fn text_role_and_button_variant_update_without_a_new_entity() {
    let (mut app, parent) = world();
    let node = NodeTree::new("Text", "line")
        .prop("content", "Hello")
        .prop("role", "title");
    let (mut bindings, root) = paint(&mut app, parent, &node);
    assert_eq!(app.world().get::<Label>(root).unwrap().text, "Hello");
    let next = NodeTree::new("Text", "line")
        .prop("content", "Goodbye")
        .prop("role", "caption");
    let again = bindings.sync(app.world_mut(), parent, &next).unwrap();
    assert_eq!(again, root);
    assert_eq!(app.world().get::<Label>(root).unwrap().text, "Goodbye");

    let button = NodeTree::new("Button", "save")
        .prop("label", "Save")
        .prop("variant", "primary");
    let mut commands = ViewBindings::new();
    commands.set_command("save", 7);
    let button_root = commands.sync(app.world_mut(), parent, &button).unwrap();
    app.update();
    let renamed = NodeTree::new("Button", "save")
        .prop("label", "Saved")
        .prop("variant", "destructive");
    let again = commands.sync(app.world_mut(), parent, &renamed).unwrap();
    app.update();
    assert_eq!(again, button_root);
    assert_eq!(
        find_label(app.world(), button_root).as_deref(),
        Some("Saved")
    );
    assert!(
        commands.diagnostics().is_empty(),
        "destructive is a known variant: {:?}",
        commands.diagnostics()
    );
}

#[test]
fn kind_change_evicts_the_previous_widget() {
    let (mut app, parent) = world();
    let glow = NodeTree::new("Glow", "slot")
        .prop("radius", 12.0)
        .child(NodeTree::new("Text", "slot/body").prop("content", "Lit"));
    let (mut bindings, root) = paint(&mut app, parent, &glow);
    assert!(app.world().get::<rndr_core::fx::Glow>(root).is_some());
    let text = NodeTree::new("Text", "slot").prop("content", "Plain");
    let again = bindings.sync(app.world_mut(), parent, &text).unwrap();
    app.update();
    assert_ne!(again, root);
    assert!(!app.world().is_alive(root));
    assert!(bindings.get("slot/body").is_none());
    assert_eq!(app.world().get::<Label>(again).unwrap().text, "Plain");
}

#[test]
fn bad_props_are_diagnostics() {
    let (mut app, parent) = world();
    let mut bindings = ViewBindings::new();
    let missing = NodeTree::new("Switch", "power");
    let err = bindings
        .sync(app.world_mut(), parent, &missing)
        .unwrap_err()
        .to_string();
    assert!(err.contains("prop 'label' is missing"), "{err}");

    let blank = NodeTree::new("Button", "go").prop("label", "  ");
    let err = bindings
        .sync(app.world_mut(), parent, &blank)
        .unwrap_err()
        .to_string();
    assert!(err.contains("blank"), "{err}");

    let nudged = NodeTree::new("Card", "card")
        .prop("surface", "glss")
        .prop("elevation", 8_i64)
        .prop("extra", true);
    bindings.sync(app.world_mut(), parent, &nudged).unwrap();
    let notes = bindings
        .diagnostics()
        .iter()
        .map(|note| note.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(notes.contains("unknown surface 'glss'"), "{notes}");
    assert!(
        notes.contains("expected Float and received Int 8"),
        "{notes}"
    );
    assert!(notes.contains("unknown prop 'extra'"), "{notes}");
    assert_eq!(
        app.world()
            .get::<rndr_core::light::Elevation>(bindings.get("card").unwrap().root)
            .map(|elevation| elevation.0),
        Some(8.0)
    );

    let text_bool = NodeTree::new("Switch", "power")
        .prop("label", "Power")
        .prop("value", "true");
    bindings.sync(app.world_mut(), parent, &text_bool).unwrap();
    let notes = bindings
        .diagnostics()
        .iter()
        .map(|note| note.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(notes.contains("expected Bool"), "{notes}");
    let switch = bindings.get("power").unwrap().root;
    assert!(SwitchHandle { root: switch }.checked(app.world()).unwrap());

    let unknown = NodeTree::new("Grid", "g");
    let err = bindings
        .sync(app.world_mut(), parent, &unknown)
        .unwrap_err()
        .to_string();
    assert!(err.contains("unknown element 'Grid'"), "{err}");
    assert!(err.contains("rndr-view/v0"), "{err}");
}

#[test]
fn controlled_events_route_to_catalog_payloads() {
    let (mut app, parent) = world();
    let node = NodeTree::new("Card", "card").child(
        NodeTree::new("Switch", "power")
            .prop("label", "Power")
            .prop("value", false),
    );
    let (bindings, _) = paint(&mut app, parent, &node);
    let switch = bindings.get("power").unwrap().root;
    send(
        app.world_mut(),
        SwitchChanged {
            entity: switch,
            checked: true,
        },
    );
    app.update();
    let routed = drain_events(app.world());
    let change = routed
        .iter()
        .find(|event| event.entity == switch)
        .expect("switch route");
    assert_eq!(change.event, "change");
    assert_eq!(change.source, "SwitchChanged");
    assert_eq!(change.payload[0].name, "value");
    assert_eq!(change.payload[0].value, PayloadValue::Bool(true));
    assert!(
        !SwitchHandle { root: switch }.checked(app.world()).unwrap(),
        "the switch keeps the mounted value until the host projects a new one"
    );
    let _ = events::<SwitchChanged>(app.world());

    let slider_parent = app.world_mut().spawn((Layout {
        width: Size::Px(280.0),
        height: Size::Px(64.0),
        ..Layout::column()
    },));
    let slider = NodeTree::new("Slider", "level")
        .prop("label", "Level")
        .prop("value", 1.0);
    let (slider_bindings, _) = paint(&mut app, slider_parent, &slider);
    let slider_root = slider_bindings.get("level").unwrap().root;
    send(
        app.world_mut(),
        SliderChange {
            control: slider_root,
            value: 25.0,
        },
    );
    app.update();
    let routed = drain_events(app.world());
    let change = routed
        .iter()
        .find(|event| event.entity == slider_root)
        .unwrap();
    assert_eq!(change.payload[0].value, PayloadValue::Float(25.0));
    assert_eq!(slider_value(app.world(), slider_root), Some(1.0));

    let check_parent = app.world_mut().spawn((Layout {
        width: Size::Px(280.0),
        height: Size::Px(40.0),
        ..Layout::column()
    },));
    let check = NodeTree::new("Checkbox", "done")
        .prop("label", "Done")
        .prop("value", false);
    let (check_bindings, _) = paint(&mut app, check_parent, &check);
    let check_root = check_bindings.get("done").unwrap().root;
    send(
        app.world_mut(),
        SelectionChange {
            control: check_root,
            value: SelectionValue::Checked(true),
        },
    );
    app.update();
    let routed = drain_events(app.world());
    let change = routed
        .iter()
        .find(|event| event.source == "SelectionChange" && event.entity == check_root)
        .unwrap();
    assert_eq!(change.payload[0].value, PayloadValue::Bool(true));

    let click = route_action_intent(&rndr_core::ActionIntent {
        entity: check_root,
        name: "rndr-ui:Command(7)".into(),
    });
    assert_eq!(click.event, "click");
    assert!(click.payload.is_empty());
}

#[test]
fn a_leaf_reports_unexpected_children_and_still_mounts() {
    let (mut app, parent) = world();
    let mut bindings = ViewBindings::new();
    let node = NodeTree::new("Text", "line")
        .prop("content", "Hi")
        .child(NodeTree::new("Text", "nested").prop("content", "No"));
    let root = bindings.sync(app.world_mut(), parent, &node).unwrap();
    assert!(app.world().is_alive(root));
    assert!(bindings.get("nested").is_none());
    let notes = bindings
        .diagnostics()
        .iter()
        .map(|note| note.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(notes.contains("does not take children"), "{notes}");
}

#[test]
fn progress_busy_and_callout_accept_their_props() {
    let (mut app, parent) = world();
    let node = NodeTree::new("Surface", "plane")
        .prop("surface", "raised")
        .prop("elevation", 4.0)
        .child(
            NodeTree::new("Callout", "note")
                .prop("tone", "warning")
                .prop("title", "Check")
                .child(
                    NodeTree::new("ProgressBar", "bar")
                        .prop("label", "Upload")
                        .prop("busy", true),
                ),
        );
    let (bindings, root) = paint(&mut app, parent, &node);
    assert!(app.world().is_alive(root));
    assert!(bindings.get("bar").is_some());
    assert!(bindings.get("note").unwrap().content != bindings.get("note").unwrap().root);
}
