#![cfg(target_os = "linux")]
//! Software-renderer PNG goldens for elements whose pixels the adapter can draw.
//!
//! Compare with a max channel delta of 40, the tolerance used for headless
//! readback. Glass is checked separately: a software adapter that cannot run
//! the optical pass leaves the card on its opaque fallback, and that case is
//! covered by the structure test instead of a pixel golden.
//!
//! Refresh the stored PNG with `RNDR_UPDATE_GOLDEN=1`.

use rndr_core::{App, Color, Layout, Material, Size, Viewport};
use rndr_render::{decode, encode_png, ExportError, Exporter, RgbaImage};
use rndr_ui::{InteractionMotion, UiPlugin};
use rndr_view::{NodeTree, ViewBindings};

const TOLERANCE: u8 = 40;

fn scene() -> App {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(InteractionMotion::snap());
    app.world_mut().insert_resource(Viewport::new(280.0, 560.0));
    let parent = app.world_mut().spawn((
        Layout {
            width: Size::Px(280.0),
            height: Size::Px(560.0),
            padding: 12.0,
            gap: 8.0,
            ..Layout::column()
        },
        Color::rgb(0.96, 0.96, 0.97),
    ));
    let node = NodeTree::new("Surface", "page")
        .prop("surface", "canvas")
        .child(
            NodeTree::new("Text", "title")
                .prop("content", "Gallery")
                .prop("role", "title"),
        )
        .child(
            NodeTree::new("Card", "card")
                .prop("title", "Notes")
                .prop("surface", "raised")
                .child(
                    NodeTree::new("Text", "body")
                        .prop("content", "A solid card")
                        .prop("role", "reading"),
                ),
        )
        .child(
            NodeTree::new("Callout", "note")
                .prop("title", "Saved")
                .prop("tone", "success"),
        )
        .child(
            NodeTree::new("Badge", "badge")
                .prop("label", "New")
                .prop("tone", "accent"),
        )
        .child(
            NodeTree::new("Button", "save")
                .prop("label", "Save")
                .prop("variant", "primary"),
        )
        .child(
            NodeTree::new("Switch", "power")
                .prop("label", "Power")
                .prop("value", true),
        )
        .child(
            NodeTree::new("Checkbox", "done")
                .prop("label", "Done")
                .prop("value", true),
        )
        .child(
            NodeTree::new("Slider", "level")
                .prop("label", "Level")
                .prop("value", 40.0),
        )
        .child(
            NodeTree::new("ProgressBar", "bar")
                .prop("label", "Sync")
                .prop("value", 0.5),
        )
        .child(
            NodeTree::new("ProgressRing", "ring")
                .prop("label", "Sync")
                .prop("value", 0.25)
                .prop("size", 28.0),
        )
        .child(
            NodeTree::new("Avatar", "ada")
                .prop("name", "Ada Lovelace")
                .prop("status", "online"),
        );
    let mut bindings = ViewBindings::new();
    bindings
        .sync(app.world_mut(), parent, &node)
        .unwrap_or_else(|err| panic!("{err}"));
    app.update();
    app
}

fn render(app: &mut App) -> Result<(RgbaImage, String), ExportError> {
    let mut exporter = Exporter::new()?;
    let name = exporter.adapter_name().to_string();
    let frame = rndr_paint::frame(app);
    let image = exporter.render_frame(Some(app.world()), &frame, 280, 560, 1.0)?;
    Ok((image, name))
}

fn max_delta(left: &[u8], right: &[u8]) -> u8 {
    left.iter()
        .zip(right)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0)
}

/// Linux CI renders with lavapipe. The golden is that software path.
#[test]
fn solid_elements_match_the_golden() {
    let mut app = scene();
    let (image, adapter) = match render(&mut app) {
        Ok(rendered) => rendered,
        Err(ExportError::NoAdapter) => {
            eprintln!(
                "rndr_view pixels: no graphics adapter; structure tests cover these elements"
            );
            return;
        }
        Err(err) => panic!("{err:?}"),
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/gallery.png");
    let png = encode_png(&image).unwrap();
    if std::env::var_os("RNDR_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &png).unwrap();
        return;
    }
    let stored = std::fs::read(&path).unwrap_or_else(|_| {
        panic!(
            "missing {} — rerun with RNDR_UPDATE_GOLDEN=1 (adapter {adapter})",
            path.display()
        )
    });
    let decoded = decode(&stored).unwrap_or_else(|err| panic!("{err:?}"));
    assert_eq!(decoded.width, image.width);
    assert_eq!(decoded.height, image.height);
    let delta = max_delta(&decoded.rgba, &image.rgba);
    assert!(
        delta <= TOLERANCE,
        "gallery golden differed by {delta}, tolerance {TOLERANCE}, adapter {adapter}"
    );
}

/// Linux CI renders with lavapipe. Other platforms keep the structure assertion
/// in `tests/structure.rs`, because glass shading is not stable across GPUs.
#[test]
fn glass_card_pixels_or_structure() {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    app.world_mut().insert_resource(InteractionMotion::snap());
    app.world_mut().insert_resource(Viewport::new(220.0, 140.0));
    let parent = app.world_mut().spawn((
        Layout {
            width: Size::Px(220.0),
            height: Size::Px(140.0),
            padding: 16.0,
            ..Layout::column()
        },
        Color::rgb(0.85, 0.15, 0.2),
    ));
    let glass = NodeTree::new("Card", "card")
        .prop("title", "Glass")
        .prop("surface", "glass")
        .prop("elevation", 12.0)
        .child(
            NodeTree::new("Text", "body")
                .prop("content", "Through the card")
                .prop("role", "reading"),
        );
    let mut bindings = ViewBindings::new();
    let root = bindings.sync(app.world_mut(), parent, &glass).unwrap();
    app.update();
    assert!(
        app.world().get::<Material>(root).is_some(),
        "glass still mounts Material when the renderer cannot shade it"
    );

    let mut exporter = match Exporter::new() {
        Ok(exporter) => exporter,
        Err(ExportError::NoAdapter) => return,
        Err(err) => panic!("{err:?}"),
    };
    let frame = rndr_paint::frame(&mut app);
    let glass_image = exporter
        .render_frame(Some(app.world()), &frame, 220, 140, 1.0)
        .unwrap();

    let solid = NodeTree::new("Card", "card")
        .prop("title", "Glass")
        .prop("surface", "solid")
        .child(
            NodeTree::new("Text", "body")
                .prop("content", "Through the card")
                .prop("role", "reading"),
        );
    bindings.sync(app.world_mut(), parent, &solid).unwrap();
    app.update();
    let frame = rndr_paint::frame(&mut app);
    let solid_image = exporter
        .render_frame(Some(app.world()), &frame, 220, 140, 1.0)
        .unwrap();
    let delta = max_delta(&glass_image.rgba, &solid_image.rgba);
    let adapter = exporter.adapter_name().to_string();
    if delta <= TOLERANCE {
        eprintln!(
            "rndr_view pixels: adapter '{adapter}' did not change glass versus a solid card (delta {delta}); structure test covers Material and elevation"
        );
        return;
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/glass.png");
    let png = encode_png(&glass_image).unwrap();
    if std::env::var_os("RNDR_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &png).unwrap();
        return;
    }
    let stored = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(_) => {
            eprintln!(
                "rndr_view pixels: adapter '{adapter}' drew glass (delta {delta} vs solid) and tests/goldens/glass.png is absent. Structure assertions passed. Rerun with RNDR_UPDATE_GOLDEN=1 to store the image."
            );
            return;
        }
    };
    let decoded = decode(&stored).unwrap();
    let golden_delta = max_delta(&decoded.rgba, &glass_image.rgba);
    assert!(
        golden_delta <= TOLERANCE,
        "glass golden differed by {golden_delta} on {adapter}"
    );
}
