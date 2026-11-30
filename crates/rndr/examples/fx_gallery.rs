//! Built-in effects from `rndr::fx`: a mesh gradient hero with grain, a
//! glowing button, a shimmer placeholder, a card that combines them, and
//! an aurora night sky with sparkles.
//! They need no effect registration.
//!
//! `--capture PATH` writes a 2x PNG at a fixed moment; `--still` holds the
//! moving effects still (as under reduced motion).
use rndr::fx::{Aurora, Glow, Grain, MeshGradient, Shimmer, Sparkles};
use rndr::motion::MotionSettings;
use rndr::*;
use std::time::Duration;

const W: f32 = 720.;
const H: f32 = 700.;
const INK: Color = Color::rgb(0.95, 0.97, 1.0);

fn sized(w: Size, h: f32) -> Layout {
    Layout {
        width: w,
        height: Size::Px(h),
        ..Layout::column()
    }
}
fn label(w: &mut World, parent: Entity, text: &str, size: f32, weight: u16) {
    let e = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(size * 2.0),
            ..Layout::column()
        },
        Label::new(text).with_color(INK),
        TextStyle {
            size,
            weight,
            ..Default::default()
        },
    ));
    set_parent(w, e, parent);
}

fn build() -> App {
    let mut app = App::new();
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(ParleyText::bundled()));
    let page = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Color::rgb(0.07, 0.08, 0.10),
    ));
    let root = w.spawn((Layout {
        width: Size::Fill,
        height: Size::Px(420.),
        padding: 28.,
        gap: 4.,
        ..Layout::row()
    },));
    set_parent(w, root, page);
    // Bottom: an aurora night sky with sparkles over it, and sparkles alone.
    let sky_row = w.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        padding: 28.,
        gap: 28.,
        ..Layout::row()
    },));
    set_parent(w, sky_row, page);
    let sky = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 24.,
            ..Layout::column()
        },
        Radius(24.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.03, 0.05, 0.10),
        Aurora::new([
            Color::rgb(0.15, 0.85, 0.55),
            Color::rgb(0.25, 0.60, 0.95),
            Color::rgb(0.70, 0.35, 0.90),
        ])
        .animated(),
        Sparkles::new(Color::rgb(0.95, 0.97, 1.0))
            .density(6.)
            .size(4.)
            .animated(),
    ));
    set_parent(w, sky, sky_row);
    label(w, sky, "Aurora", 26., 700);
    let stars = w.spawn((
        Layout {
            width: Size::Px(220.),
            height: Size::Fill,
            padding: 24.,
            ..Layout::column()
        },
        Radius(24.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.16, 0.10, 0.26),
        Sparkles::new(Color::rgb(1.0, 0.88, 0.60))
            .density(14.)
            .size(6.)
            .animated(),
    ));
    set_parent(w, stars, sky_row);
    label(w, stars, "Sparkles", 22., 700);

    // Left: a mesh-gradient hero with film grain over it.
    let hero = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 26.,
            gap: 6.,
            ..Layout::column()
        },
        Radius(28.),
        CornerSmoothing::CONTINUOUS,
        MeshGradient::new([
            Color::rgb(0.20, 0.45, 0.85),
            Color::rgb(0.85, 0.35, 0.55),
            Color::rgb(0.95, 0.70, 0.35),
        ])
        .animated(),
        Grain::new(0.07).animated(),
    ));
    set_parent(w, hero, root);
    label(w, hero, "Mesh gradient", 26., 700);
    label(w, hero, "Drifting colours under film grain.", 15., 400);

    // Right: a glowing button and two shimmer placeholders.
    // Padding leaves the glow room: like a shadow, it is clipped by its parent.
    let side = w.spawn((Layout {
        width: Size::Px(312.),
        height: Size::Fill,
        padding: 28.,
        gap: 22.,
        ..Layout::column()
    },));
    set_parent(w, side, root);
    let button = w.spawn((
        sized(Size::Fill, 52.),
        Radius(26.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.30, 0.50, 1.0),
        Glow::new(Color::rgb(0.35, 0.55, 1.0))
            .radius(16.)
            .intensity(0.7)
            .pulsing(),
        Align::center(),
    ));
    set_parent(w, button, side);
    label(w, button, "Glowing button", 16., 600);
    let card = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 18.,
            gap: 12.,
            ..Layout::column()
        },
        Radius(20.),
        CornerSmoothing::CONTINUOUS,
        Color::rgb(0.13, 0.14, 0.17),
    ));
    set_parent(w, card, side);
    for (width, height) in [(Size::Px(140.), 14.), (Size::Fill, 14.), (Size::Fill, 60.)] {
        let block = w.spawn((
            sized(width, height),
            Radius(7.),
            CornerSmoothing::CONTINUOUS,
            Color::rgb(0.20, 0.21, 0.25),
            Shimmer::new(Color::rgb(1.0, 1.0, 1.0)).strength(0.14),
        ));
        set_parent(w, block, card);
    }
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if args.iter().any(|a| a == "--still") {
        app.world_mut().insert_resource(MotionSettings {
            reduced_motion: true,
            ..Default::default()
        });
    }
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        app.update();
        clock.advance(Duration::from_millis(700));
        app.update();
        let frame = rndr_paint::frame(&mut app);
        let mut exporter = rndr::Exporter::new()?;
        let image =
            exporter.render_frame(Some(app.world()), &frame, 2 * W as u32, 2 * H as u32, 2.)?;
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Effects".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_at(still: bool, glow: bool, ms: u64) -> Vec<u8> {
        let mut app = build();
        if still {
            app.world_mut().insert_resource(MotionSettings {
                reduced_motion: true,
                ..Default::default()
            });
        }
        if !glow {
            let w = app.world_mut();
            for e in w.entities_with::<Glow>() {
                w.remove::<Glow>(e);
            }
        }
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        app.update();
        clock.advance(Duration::from_millis(ms));
        app.update();
        let frame = rndr_paint::frame(&mut app);
        rndr::Exporter::new()
            .expect("GPU required")
            .render_frame(Some(app.world()), &frame, W as u32, H as u32, 1.)
            .unwrap()
            .rgba
    }

    #[test]
    #[ignore = "requires a real GPU for renderer readback"]
    fn builtin_effects_draw_unregistered_move_and_hold_still() {
        assert_ne!(
            render_at(false, true, 200),
            render_at(false, true, 900),
            "effects move"
        );
        assert_eq!(
            render_at(true, true, 200),
            render_at(true, true, 900),
            "held still"
        );
        // The glow lights pixels around the button that are canvas without it.
        let (with, without) = (render_at(true, true, 0), render_at(true, false, 0));
        let lit = with
            .chunks_exact(4)
            .zip(without.chunks_exact(4))
            .filter(|(a, b)| a[2] > b[2].saturating_add(8))
            .count();
        assert!(lit > 500, "glow halo pixels: {lit}");
    }
}
