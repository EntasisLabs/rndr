//! Live tuning: values registered on first read, a panel that mirrors them,
//! edits from its sliders and switches, Copy and Reset.
use rndr_core::*;
use rndr_ui::tune::{self, TunePanel};
use rndr_ui::{UiId, UiPlugin};

fn sim() -> (Sim, Entity) {
    let mut sim = Sim::new();
    sim.app.add_plugin(UiPlugin);
    sim.world().insert_resource(Viewport::new(400.0, 600.0));
    let root = sim.world().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    sim.update();
    (sim, root)
}

/// The live entity behind the access node named `name` with `role`.
fn control(sim: &mut Sim, name: &str, role: AccessRole) -> Entity {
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

fn key(sim: &mut Sim, named: NamedKey) {
    sim.world().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(named, Modifiers::default())];
    sim.update();
    sim.world().resource_mut::<Input>().unwrap().keys.clear();
    sim.update();
}

#[test]
fn values_register_once_clamp_and_list_in_order() {
    let mut world = World::new();
    assert_eq!(
        tune::number(&mut world, "Bounce", 2.0, 0.0..=1.0),
        1.0,
        "clamped"
    );
    assert!(tune::toggle(&mut world, "Blur", true));
    assert_eq!(
        tune::number(&mut world, "Bounce", 0.1, 0.0..=1.0),
        1.0,
        "first default wins"
    );
    assert!(tune::set(&mut world, "Bounce", 0.25));
    assert!(!tune::set(&mut world, "Missing", 1.0));
    tune::set(&mut world, "Blur", 0.0);
    assert_eq!(tune::values(&world), "Bounce = 0.25\nBlur = false");
    tune::reset(&mut world);
    assert_eq!(tune::values(&world), "Bounce = 1\nBlur = true");
}

#[test]
fn the_panel_mirrors_values_and_its_controls_edit_them() {
    let (mut s, root) = sim();
    tune::number(s.world(), "Bounce", 0.5, 0.0..=1.0);
    TunePanel::mount(s.world(), root, UiId(40)).unwrap();
    s.update();
    // A value registered later gets a row too.
    tune::toggle(s.world(), "Blur", false);
    s.update();
    s.update();
    let slider = control(&mut s, "Bounce", AccessRole::Slider);
    let switch = control(&mut s, "Blur", AccessRole::Switch);
    request_focus(s.world(), slider);
    s.update();
    key(&mut s, NamedKey::ArrowRight);
    let bounce = tune::number(s.world(), "Bounce", 0.5, 0.0..=1.0);
    assert!((bounce - 0.51).abs() < 1e-4, "one step right: {bounce}");
    assert_eq!(try_activate(s.world(), switch), ActivationResult::Accepted);
    s.update();
    s.update();
    assert!(tune::toggle(s.world(), "Blur", false), "switched on");
    // A value set in code shows on the slider.
    tune::set(s.world(), "Bounce", 0.9);
    s.update();
    s.update();
    assert_eq!(s.world().get::<NumericAccess>(slider).unwrap().value, 0.9);
}

#[test]
fn copy_puts_the_values_on_the_clipboard_and_reset_restores_them() {
    let (mut s, root) = sim();
    tune::number(s.world(), "Speed", 2.0, 0.0..=4.0);
    TunePanel::mount(s.world(), root, UiId(41)).unwrap();
    s.update();
    tune::set(s.world(), "Speed", 3.0);
    let copy = control(&mut s, "Copy values", AccessRole::Button);
    try_activate(s.world(), copy);
    s.update();
    s.update();
    assert_eq!(s.world().resource::<Clipboard>().unwrap().text, "Speed = 3");
    let reset = control(&mut s, "Reset", AccessRole::Button);
    try_activate(s.world(), reset);
    s.update();
    s.update();
    assert_eq!(tune::number(s.world(), "Speed", 2.0, 0.0..=4.0), 2.0);
}
