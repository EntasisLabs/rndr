//! Mount a glass card, a switch, and a slider through `rndr_view` adapters.
//!
//! ```text
//! cargo run -p rndr_view --example rndr_view_gallery
//! ```

use rndr_core::{App, Layout, Material, Size, Viewport};
use rndr_ui::{SwitchHandle, UiPlugin};
use rndr_view::{slider_value, NodeTree, ViewBindings};

fn main() {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(Viewport::new(360.0, 240.0));
    let parent = app.world_mut().spawn((Layout {
        width: Size::Px(360.0),
        height: Size::Px(240.0),
        ..Layout::column()
    },));
    let node = NodeTree::new("Card", "card")
        .prop("title", "Gallery")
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
                .prop("value", 40.0)
                .prop("min", 0.0)
                .prop("max", 100.0),
        );

    let mut bindings = ViewBindings::new();
    let root = match bindings.sync(app.world_mut(), parent, &node) {
        Ok(root) => root,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    };
    app.update();

    for note in bindings.diagnostics() {
        eprintln!("{note}");
    }
    if !bindings.diagnostics().is_empty() {
        std::process::exit(1);
    }

    let glass = app.world().get::<Material>(root).is_some();
    let elevation = app
        .world()
        .get::<rndr_core::light::Elevation>(root)
        .map(|height| height.0);
    let switch = bindings.get("power").expect("switch").root;
    let slider = bindings.get("level").expect("slider").root;
    let checked = SwitchHandle { root: switch }
        .checked(app.world())
        .expect("switch value");
    let level = slider_value(app.world(), slider);

    println!("card {root:?} glass={glass} elevation={elevation:?}");
    println!("switch {switch:?} checked={checked}");
    println!("slider {slider:?} value={level:?}");

    if !glass || elevation != Some(12.0) || !checked || level != Some(40.0) {
        eprintln!("gallery did not mount the glass card, switch, and slider");
        std::process::exit(1);
    }
}
