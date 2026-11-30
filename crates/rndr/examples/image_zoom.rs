//! Image zoom and pan: two `ImageZoom` viewers over one generated picture.
//! Drag to pan, Ctrl/⌘ + wheel or pinch to zoom about the pointer, wheel to
//! pan once zoomed, double-click to toggle, and `+`/`-`/`0`/`1`/arrows with
//! focus. The caption follows each viewer's `ZoomChanged`.
//!
//! `--capture PATH` writes a 2x PNG with the right viewer zoomed in.
use rndr::ui::{
    self, ImageZoom, ImageZoomProps, SurfaceAppearance, Token, Typography, UiId, ZoomChanged,
    ZoomPan,
};
use rndr::*;

const W: f32 = 900.;
const H: f32 = 520.;
const PICTURE: u64 = 1;
const SIZE: [u32; 2] = [1600, 1000];

/// Sky, sun, layered hills and a fine grid, so zooming shows real detail.
fn picture() -> Vec<u8> {
    let [w, h] = SIZE;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c = [0.98 - 0.5 * v, 0.62 - 0.2 * v, 0.45 + 0.4 * v];
            let sun = (((u - 0.68) * 1.6).powi(2) + (v - 0.34).powi(2)).sqrt();
            if sun < 0.12 {
                c = [1.0, 0.92, 0.7];
            }
            for (i, (base, amp, freq)) in [(0.58, 0.05, 9.0), (0.68, 0.06, 5.0), (0.8, 0.04, 13.0)]
                .into_iter()
                .enumerate()
            {
                if v > base + amp * (u * freq + i as f32).sin() {
                    let k = 0.35 - 0.1 * i as f32;
                    c = [k * 0.6, k * 0.9, k * 1.3];
                }
            }
            if x % 80 == 0 || y % 80 == 0 {
                c = c.map(|ch| ch * 0.8 + 0.2);
            }
            let byte = |ch: f32| (ch.clamp(0.0, 1.0) * 255.0) as u8;
            rgba.extend_from_slice(&[byte(c[0]), byte(c[1]), byte(c[2]), 255]);
        }
    }
    rgba
}

struct Screen {
    left: (Entity, Entity),
    right: (Entity, Entity),
}

fn caption(view: ZoomPan) -> String {
    format!(
        "×{:.2} · centre {:.2}, {:.2}",
        view.zoom, view.center[0], view.center[1]
    )
}

fn viewer(w: &mut World, parent: Entity, id: u64, title: &str, view: ZoomPan) -> (Entity, Entity) {
    let card = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 16.,
            gap: 10.,
            ..Layout::column()
        },
        Radius(22.),
        CornerSmoothing::CONTINUOUS,
    ));
    w.insert(
        card,
        SurfaceAppearance::glass(Material::glass().roughness(0.3), Token::Content),
    );
    set_parent(w, card, parent);
    ui::text(w, card, title, Typography::Heading).unwrap();
    let frame = w.spawn((Layout {
        width: Size::Fill,
        height: Size::Px(380.),
        ..Layout::column()
    },));
    set_parent(w, frame, card);
    let zoom = ImageZoom::mount(
        w,
        frame,
        UiId(id),
        ImageZoomProps::new(title, PICTURE, SIZE.map(|v| v as f32)).radius(14.),
        view,
    )
    .unwrap();
    let label = ui::text(w, card, &caption(view), Typography::Secondary).unwrap();
    (zoom.root, label)
}

fn update(w: &mut World) {
    let (left, right) = {
        let s = w.resource::<Screen>().unwrap();
        (s.left, s.right)
    };
    for change in events::<ZoomChanged>(w).to_vec() {
        for (root, label) in [left, right] {
            if change.source == root {
                if let Some(text) = w.get_mut::<Label>(label) {
                    text.text = caption(change.view);
                }
            }
        }
    }
}

fn build(zoomed: bool) -> App {
    let mut app = App::new();
    app.add_plugin(ui::UiPlugin);
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(ParleyText::bundled()));
    ui::apply_theme_bridge(
        w,
        ui::UiTheme {
            appearance: ui::Appearance::Dark,
            ..Default::default()
        },
    );
    load_rgba(w, PICTURE, SIZE[0], SIZE[1], picture()).expect("generated picture");
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 24.,
            gap: 24.,
            ..Layout::row()
        },
        Color::rgb(0.12, 0.14, 0.2),
    ));
    let left = viewer(w, root, 1, "Fit", ZoomPan::FIT);
    let detail = if zoomed {
        ZoomPan {
            zoom: 4.0,
            center: [0.66, 0.36],
        }
    } else {
        ZoomPan::FIT
    };
    let right = viewer(w, root, 2, "Detail", detail);
    w.insert_resource(Screen { left, right });
    app.add_system(Schedule::Update, update);
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let mut app = build(true);
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        for _ in 0..10 {
            clock.advance(std::time::Duration::from_millis(16));
            app.update();
        }
        let frame = rndr_paint::frame(&mut app);
        let mut exporter = rndr::Exporter::new()?;
        let image =
            exporter.render_frame(Some(app.world()), &frame, 2 * W as u32, 2 * H as u32, 2.)?;
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        let mut app = build(false);
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Image zoom".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
