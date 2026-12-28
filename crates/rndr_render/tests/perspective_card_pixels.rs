//! A card with text and controls stays legible turned in perspective, and a
//! two-sided card flips: the front hides its backface past 90° and the back
//! shows.
//!
//! Set `RNDR_PERSPECTIVE_PNGS` to a directory to write the frames as PNGs.

use rndr_core::{
    set_parent, Backface, Color, Entity, Label, Layout, Perspective, Radius, Shadow, Shadows, Sim,
    Size, Transform, Viewport, World,
};
use rndr_render::{encode_png, Exporter, RgbaImage};

const W: f32 = 560.0;
const H: f32 = 320.0;
const CARD_W: f32 = 380.0;
const CARD_H: f32 = 160.0;
const PAGE: Color = Color::rgb(0.11, 0.12, 0.15);
const CARD: Color = Color::rgb(0.97, 0.97, 0.95);
const BACK: Color = Color::rgb(0.20, 0.36, 0.78);
const INK: Color = Color::rgb(0.08, 0.08, 0.1);

fn node(w: &mut World, parent: Entity, layout: Layout) -> Entity {
    let e = w.spawn((layout,));
    set_parent(w, e, parent);
    e
}

fn text(w: &mut World, parent: Entity, s: &str, color: Color) -> Entity {
    let e = w.spawn((
        Label::new(s).with_color(color),
        Layout {
            width: Size::Hug,
            height: Size::Hug,
            ..Layout::row()
        },
    ));
    set_parent(w, e, parent);
    e
}

fn button(w: &mut World, parent: Entity, s: &str, fill: Color, ink: Color) {
    let b = node(
        w,
        parent,
        Layout {
            width: Size::Hug,
            height: Size::Hug,
            padding: 8.0,
            ..Layout::row()
        },
    );
    w.insert(b, fill);
    w.insert(b, Radius(8.0));
    text(w, b, s, ink);
}

/// A card face: title, body text, and two buttons.
fn face(w: &mut World, parent: Entity, back: bool) -> Entity {
    let card = node(
        w,
        parent,
        Layout {
            width: Size::Px(CARD_W),
            height: Size::Px(CARD_H),
            padding: 18.0,
            gap: 12.0,
            ..Layout::column()
        },
    );
    w.insert(card, if back { BACK } else { CARD });
    w.insert(card, Radius(16.0));
    w.insert(
        card,
        Shadows(vec![Shadow::drop(
            6.0,
            18.0,
            Color::rgba(0.0, 0.0, 0.0, 0.45),
        )]),
    );
    let ink = if back { CARD } else { INK };
    if back {
        text(w, card, "BACK SIDE", ink);
        text(w, card, "Shown past ninety", ink);
    } else {
        text(w, card, "Perspective", ink);
        text(w, card, "Text stays crisp", ink);
        let row = node(
            w,
            card,
            Layout {
                width: Size::Fill,
                height: Size::Hug,
                gap: 10.0,
                ..Layout::row()
            },
        );
        button(w, row, "Cancel", Color::rgb(0.86, 0.87, 0.9), INK);
        button(w, row, "Flip", Color::rgb(0.2, 0.45, 0.95), CARD);
    }
    card
}

/// The page with a front card centered and, when `two_sided`, its back laid
/// out below and moved onto it.
fn scene(two_sided: bool) -> (Sim, Entity, Option<Entity>) {
    let mut sim = Sim::new();
    let w = sim.world();
    w.insert_resource(Viewport::new(W, H));
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 80.0,
            gap: 0.0,
            ..Layout::column()
        },
        PAGE,
    ));
    // Centered horizontally by padding the column.
    w.insert(
        root,
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: (W - CARD_W) / 2.0,
            ..Layout::column()
        },
    );
    let front = face(w, root, false);
    let back = two_sided.then(|| {
        let back = face(w, root, true);
        w.insert(back, Transform::translate(0.0, -CARD_H));
        back
    });
    (sim, front, back)
}

fn render(sim: &mut Sim, scale: f32) -> RgbaImage {
    sim.update();
    sim.update();
    let mut exporter = Exporter::new().expect("graphics adapter");
    let frame = rndr_paint::frame(&mut sim.app);
    exporter
        .render_frame(
            Some(sim.world()),
            &frame,
            (W * scale) as u32,
            (H * scale) as u32,
            scale,
        )
        .expect("render")
}

fn save(name: &str, image: &RgbaImage) {
    if let Some(dir) = std::env::var_os("RNDR_PERSPECTIVE_PNGS") {
        let path = std::path::Path::new(&dir).join(name);
        std::fs::write(&path, encode_png(image).expect("png")).expect("write png");
    }
}

fn luma(image: &RgbaImage, x: u32, y: u32) -> i32 {
    let i = ((y * image.width + x) * 4) as usize;
    let p = &image.rgba[i..i + 3];
    (p[0] as i32 * 3 + p[1] as i32 * 6 + p[2] as i32) / 10
}

/// Strongest step between neighbouring pixels in the box, and how many
/// steps exceed half the page-to-card contrast: crisp text has many.
fn edges(image: &RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> (i32, usize) {
    let mut strongest = 0;
    let mut sharp = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let d = (luma(image, x + 1, y) - luma(image, x, y)).abs();
            strongest = strongest.max(d);
            sharp += usize::from(d > 110);
        }
    }
    (strongest, sharp)
}

fn turned(turn: Perspective, scale: f32) -> RgbaImage {
    let (mut sim, front, _) = scene(false);
    sim.world().insert(front, turn);
    render(&mut sim, scale)
}

#[test]
fn text_on_a_card_turned_thirty_degrees_stays_crisp() {
    let flat = turned(Perspective::FLAT, 1.0);
    let thirty = turned(Perspective::rotate_y(30f32.to_radians()), 1.0);
    save("card-flat.png", &flat);
    save("card-y30.png", &thirty);
    // The text rows of the card: title and body, inside its padding.
    let (y0, y1) = (98, 150);
    let flat_edges = edges(&flat, 110, y0, 440, y1);
    let turned_edges = edges(&thirty, 110, y0, 440, y1);
    // Glyph strokes still go from paper to ink within a pixel or two.
    assert!(flat_edges.0 > 180, "flat text is not crisp: {flat_edges:?}");
    assert!(
        turned_edges.0 > 150,
        "turned text lost its contrast: {turned_edges:?} (flat {flat_edges:?})"
    );
    assert!(
        turned_edges.1 * 10 >= flat_edges.1 * 5,
        "turned text lost most of its sharp edges: {turned_edges:?} (flat {flat_edges:?})"
    );
}

#[test]
fn renders_turned_cards_and_a_flip() {
    for (name, turn) in [
        ("card-y-35.png", Perspective::rotate_y(-35f32.to_radians())),
        ("card-x40.png", Perspective::rotate_x(40f32.to_radians())),
        (
            "card-xy.png",
            Perspective {
                rotate_x: 20f32.to_radians(),
                rotate_y: 30f32.to_radians(),
                ..Perspective::FLAT
            },
        ),
    ] {
        save(name, &turned(turn, 2.0));
    }
    // A two-sided flip: front and back hide their backfaces.
    let mut frames = Vec::new();
    for step in 0..=6 {
        let degrees = step as f32 * 30.0;
        let (mut sim, front, back) = scene(true);
        let back = back.unwrap();
        let w = sim.world();
        let at = degrees.to_radians();
        w.insert(
            front,
            Perspective::rotate_y(at).with_backface(Backface::Hidden),
        );
        w.insert(
            back,
            Perspective::rotate_y(at - std::f32::consts::PI).with_backface(Backface::Hidden),
        );
        let image = render(&mut sim, 1.0);
        save(&format!("flip-{:03}.png", degrees as u32), &image);
        frames.push((degrees, image));
    }
    // The middle of the card: paper before 90°, the blue back after.
    let center = |image: &RgbaImage| {
        let i = (((H / 2.0) as u32 * image.width + (W / 2.0) as u32) * 4) as usize;
        [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2]]
    };
    for (degrees, image) in &frames {
        let [r, _, b] = center(image);
        if *degrees < 89.0 {
            assert!(r > 200 && b > 200, "{degrees}°: front not shown: {r} {b}");
        } else if *degrees > 91.0 {
            assert!(b > 150 && r < 120, "{degrees}°: back not shown: {r} {b}");
        }
    }
}
