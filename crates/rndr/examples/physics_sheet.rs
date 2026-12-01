//! Drag, throw and snap with `physics::Draggable`, under the scene light.
//!
//! - A bottom sheet with closed, half and open detents, dragged by its
//!   grabber. Flick it to skip a detent; Tab to it and use the arrow keys.
//! - A drawer that peeks from the left edge and flicks open or shut.
//! - A deck of cards you can toss left or right; a tossed card flies back.
//!
//! Everything lifts while held and casts a longer shadow.
//!
//! `--capture PATH` writes a 2x PNG strip of a scripted drag and flick.
use rndr::light::Elevation;
use rndr::physics::{self, DragAxis, DragSettled, Draggable};
use rndr::ui::{self, Typography};
use rndr::*;
use std::time::Duration;

const W: f32 = 900.;
const H: f32 = 600.;
const SHEET_H: f32 = 460.;
const PEEK: f32 = 72.;
const DRAWER_W: f32 = 260.;
const TOSS: f32 = 640.;

struct Scene {
    grabber: Entity,
    drawer: Entity,
    cards: Vec<Entity>,
}

fn panel(w: &mut World, parent: Entity, layout: Layout, at: Absolute, color: Color) -> Entity {
    let e = w.spawn((layout, at, Radius(22.), CornerSmoothing::CONTINUOUS, color));
    set_parent(w, e, parent);
    e
}

fn label(w: &mut World, parent: Entity, text: &str, typography: Typography) {
    let t = ui::text(w, parent, text, typography).unwrap();
    w.insert(t, Label::new(text).with_color(Color::rgb(0.22, 0.24, 0.30)));
}

fn update(w: &mut World) {
    // A card tossed off the table flies back to the deck.
    let cards = w
        .resource::<Scene>()
        .map(|s| s.cards.clone())
        .unwrap_or_default();
    let settled: Vec<DragSettled> = events::<DragSettled>(w).to_vec();
    for done in settled {
        if cards.contains(&done.entity) && done.snap != Some(1) {
            physics::snap_to(w, done.entity, 1);
        }
    }
}

fn build() -> App {
    let mut app = App::new();
    app.add_plugin(ui::UiPlugin);
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(ParleyText::bundled()));
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Color::rgb(0.86, 0.87, 0.90),
    ));
    // The deck: three cards stacked in the middle of the table.
    let mut cards = Vec::new();
    for (i, tint) in [(0.99, 0.93, 0.88), (0.90, 0.95, 0.99), (0.98, 0.98, 0.99)]
        .into_iter()
        .enumerate()
    {
        let card = panel(
            w,
            root,
            Layout {
                width: Size::Px(220.),
                height: Size::Px(150.),
                padding: 18.,
                gap: 6.,
                ..Layout::column()
            },
            Absolute {
                left: Some(W * 0.5 - 110. + i as f32 * 6.),
                top: Some(90. + i as f32 * 6.),
                ..Absolute::default()
            },
            Color::rgb(tint.0, tint.1, tint.2),
        );
        w.insert(card, Elevation(2. + i as f32 * 2.));
        w.insert(
            card,
            Draggable::new()
                .snaps([[-TOSS, 0.], [0., 0.], [TOSS, 0.]])
                .lift(18.),
        );
        label(w, card, &format!("Card {}", i + 1), Typography::Emphasis);
        label(w, card, "Toss me left or right", Typography::Secondary);
        cards.push(card);
    }
    // A drawer peeking from the left edge.
    let drawer = panel(
        w,
        root,
        Layout {
            width: Size::Px(DRAWER_W),
            height: Size::Px(H - 120.),
            padding: 20.,
            gap: 8.,
            ..Layout::column()
        },
        Absolute {
            left: Some(-DRAWER_W + 20.),
            top: Some(40.),
            ..Absolute::default()
        },
        Color::rgb(0.97, 0.97, 0.99),
    );
    w.insert(drawer, Elevation(6.));
    w.insert(
        drawer,
        Draggable::new()
            .axis(DragAxis::X)
            .bounds([0., 0.], [DRAWER_W - 20., 0.])
            .snaps([[0., 0.], [DRAWER_W - 20., 0.]])
            .lift(10.),
    );
    w.insert(drawer, Focusable);
    label(w, drawer, "Drawer", Typography::Emphasis);
    label(w, drawer, "Flick it open or shut", Typography::Secondary);
    // A bottom sheet with a grabber: closed, half and open.
    let sheet = panel(
        w,
        root,
        Layout {
            width: Size::Px(W - 160.),
            height: Size::Px(SHEET_H),
            padding: 16.,
            gap: 10.,
            ..Layout::column()
        },
        Absolute {
            left: Some(80.),
            top: Some(H - PEEK),
            ..Absolute::default()
        },
        Color::rgb(1., 1., 1.),
    );
    w.insert(sheet, Elevation(8.));
    let grabber_row = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(28.),
            ..Layout::column()
        },
        Align::center(),
    ));
    set_parent(w, grabber_row, sheet);
    let grabber = w.spawn((
        Layout {
            width: Size::Px(44.),
            height: Size::Px(6.),
            ..Layout::column()
        },
        Radius(3.),
        Color::rgb(0.75, 0.77, 0.82),
    ));
    set_parent(w, grabber, grabber_row);
    let open = -(SHEET_H - PEEK);
    w.insert(
        sheet,
        Draggable::new()
            .axis(DragAxis::Y)
            .bounds([0., open], [0., 0.])
            .snaps([[0., 0.], [0., open * 0.5], [0., open]])
            .lift(12.)
            .handle(grabber_row),
    );
    w.insert(sheet, Focusable);
    label(w, sheet, "Sheet", Typography::Emphasis);
    label(
        w,
        sheet,
        "Drag the grabber. A flick skips a detent; arrow keys step between them.",
        Typography::Secondary,
    );
    w.insert_resource(Scene {
        grabber,
        drawer,
        cards,
    });
    app.add_system(Schedule::Update, update);
    app
}

/// One scripted frame: the pointer at `at`, `ms` later.
fn frame(app: &mut App, clock: &ManualClock, at: [f32; 2], pressed: bool, down: bool, ms: u64) {
    let input = app.world_mut().resource_mut::<Input>().unwrap();
    input.pointer.position = at;
    input.pointer.pressed = pressed;
    input.pointer.down = down;
    input.pointer.released = !down && !pressed;
    clock.advance(Duration::from_millis(ms));
    app.update();
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        let away = [W - 10., 10.];
        for _ in 0..3 {
            frame(&mut app, &clock, away, false, false, 16);
        }
        let mut exporter = rndr::Exporter::new()?;
        let (fw, fh) = (2 * W as u32, 2 * H as u32);
        let mut strip = Vec::new();
        let mut shots = 0u32;
        let mut shoot = |app: &mut App| -> Result<(), Box<dyn std::error::Error>> {
            let frame = rndr_paint::frame(app);
            let image = exporter.render_frame(Some(app.world()), &frame, fw, fh, 2.)?;
            strip.extend_from_slice(&image.rgba);
            shots += 1;
            Ok(())
        };
        let (grabber, drawer, card) = {
            let s = app.world().resource::<Scene>().unwrap();
            (s.grabber, s.drawer, *s.cards.last().unwrap())
        };
        // 1. Hold the sheet's grabber and drag it halfway up: it lifts.
        let g = *app.world().get::<Rect>(grabber).unwrap();
        let mut at = [g.x + g.w * 0.5, g.y + 2.];
        frame(&mut app, &clock, at, true, true, 16);
        for _ in 0..12 {
            at[1] -= 14.;
            frame(&mut app, &clock, at, false, true, 16);
        }
        shoot(&mut app)?;
        // 2. Flick it up and let go; open the drawer from code; toss a card.
        for _ in 0..3 {
            at[1] -= 24.;
            frame(&mut app, &clock, at, false, true, 16);
        }
        frame(&mut app, &clock, at, false, false, 16);
        physics::snap_to(app.world_mut(), drawer, 1);
        let c = *app.world().get::<Rect>(card).unwrap();
        let mut at = [c.x + c.w * 0.5, c.y + c.h * 0.5];
        frame(&mut app, &clock, at, true, true, 16);
        for _ in 0..5 {
            at[0] += 22.;
            at[1] += 3.;
            frame(&mut app, &clock, at, false, true, 16);
        }
        shoot(&mut app)?;
        // 3. Let the card go mid-toss.
        frame(&mut app, &clock, at, false, false, 16);
        for _ in 0..8 {
            frame(&mut app, &clock, away, false, false, 16);
        }
        shoot(&mut app)?;
        // 4. Everything at rest: sheet open, drawer open, card back.
        for _ in 0..150 {
            frame(&mut app, &clock, away, false, false, 16);
        }
        shoot(&mut app)?;
        let image = rndr::RgbaImage {
            width: fw,
            height: fh * shots,
            rgba: strip,
        };
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Physics".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
