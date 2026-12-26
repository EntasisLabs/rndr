//! A [`rndr_core::Perspective`] turn composites its group through the true
//! homography: the near edge grows, the far edge shrinks, the pivot stays,
//! content inside the sheet lands where the plane puts it (not where an
//! affine split of the quad would), a hidden backface draws nothing, and
//! turns nest, clip and fade.
//!
//! The expected geometry comes from [`rndr_core::Perspective::homography`]
//! itself, composed by hand, so each test checks the renderer against the
//! map hit testing uses.

use rndr_core::homography::{mul, project};
use rndr_core::{
    set_parent, Backface, Color, Entity, Layout, Opacity, Perspective, Rect, Sim, Size, Transform,
    Viewport, World,
};
use rndr_render::{ExportError, Exporter, RgbaImage};

pub(crate) const W: u32 = 360;
pub(crate) const H: u32 = 260;
const PAD: f32 = 80.0;
const CARD_W: f32 = 200.0;
const CARD_H: f32 = 100.0;
/// Width of the blue band at the card's left, then the green stripe.
const BAND: f32 = 50.0;
const STRIPE: f32 = 20.0;
const PAGE: Color = Color::rgb(0.0, 0.0, 0.0);
const RED: Color = Color::rgb(1.0, 0.0, 0.0);
const GREEN: Color = Color::rgb(0.0, 1.0, 0.0);
const BLUE: Color = Color::rgb(0.0, 0.0, 1.0);

pub(crate) struct Scene {
    pub sim: Sim,
    pub card: Entity,
}

fn block(w: &mut World, parent: Entity, width: Size, color: Color) -> Entity {
    let e = w.spawn((
        Layout {
            width,
            height: Size::Fill,
            ..Layout::column()
        },
        color,
    ));
    set_parent(w, e, parent);
    e
}

/// What sits between the page and the card.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Wrap {
    None,
    /// A window-sized parent, centered on the card.
    Full,
    /// A parent exactly the card's size, which clips it.
    Tight,
}

/// A 200x100 card at (80, 80): a blue band, a green stripe, then red.
pub(crate) fn scene(wrap: Wrap) -> (Scene, Option<Entity>) {
    let mut sim = Sim::new();
    let w = sim.world();
    w.insert_resource(Viewport::new(W as f32, H as f32));
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: if wrap == Wrap::Full { 0.0 } else { PAD },
            ..Layout::column()
        },
        PAGE,
    ));
    let mut parent = root;
    let mut wrapper = None;
    if wrap != Wrap::None {
        let (width, height, padding) = match wrap {
            Wrap::Full => (Size::Fill, Size::Fill, PAD),
            _ => (Size::Px(CARD_W), Size::Px(CARD_H), 0.0),
        };
        let e = w.spawn((Layout {
            width,
            height,
            padding,
            ..Layout::column()
        },));
        set_parent(w, e, root);
        parent = e;
        wrapper = Some(e);
    }
    let card = w.spawn((Layout {
        width: Size::Px(CARD_W),
        height: Size::Px(CARD_H),
        ..Layout::row()
    },));
    set_parent(w, card, parent);
    block(w, card, Size::Px(BAND), BLUE);
    block(w, card, Size::Px(STRIPE), GREEN);
    block(w, card, Size::Fill, RED);
    (Scene { sim, card }, wrapper)
}

pub(crate) fn render(scene: &mut Scene, scale: f32) -> RgbaImage {
    scene.sim.update();
    scene.sim.update();
    let mut exporter = match Exporter::new() {
        Ok(exporter) => exporter,
        Err(ExportError::NoAdapter) => panic!("no graphics adapter"),
        Err(err) => panic!("{err}"),
    };
    let frame = rndr_paint::frame(&mut scene.sim.app);
    let (w, h) = (
        (W as f32 * scale).round() as u32,
        (H as f32 * scale).round() as u32,
    );
    exporter
        .render_frame(Some(scene.sim.world()), &frame, w, h, scale)
        .expect("render")
}

fn card_rect() -> Rect {
    Rect {
        x: PAD,
        y: PAD,
        w: CARD_W,
        h: CARD_H,
    }
}

fn window_rect() -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        w: W as f32,
        h: H as f32,
    }
}

pub(crate) fn pixel(image: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    image.rgba[i..i + 4].try_into().unwrap()
}

fn lit(p: [u8; 4]) -> bool {
    p[0] as u32 + p[1] as u32 + p[2] as u32 > 96
}

/// Rows of column `x` that are not the page, as first..=last.
fn column_span(image: &RgbaImage, x: u32) -> Option<(u32, u32)> {
    let ys: Vec<u32> = (0..image.height)
        .filter(|&y| lit(pixel(image, x, y)))
        .collect();
    Some((*ys.first()?, *ys.last()?))
}

/// Columns of row `y` where `pick` holds, as first..=last.
fn row_span(image: &RgbaImage, y: u32, pick: impl Fn([u8; 4]) -> bool) -> Option<(u32, u32)> {
    let xs: Vec<u32> = (0..image.width)
        .filter(|&x| pick(pixel(image, x, y)))
        .collect();
    Some((*xs.first()?, *xs.last()?))
}

fn green(p: [u8; 4]) -> bool {
    p[1] > 160 && p[0] < 100 && p[2] < 100
}

fn lit_count(image: &RgbaImage) -> usize {
    (0..image.height)
        .flat_map(|y| (0..image.width).map(move |x| (x, y)))
        .filter(|&(x, y)| lit(pixel(image, x, y)))
        .count()
}

/// Screen height of the card's sheet at local x (layout points), under `h`.
fn height_at(h: [f32; 9], x: f32) -> f32 {
    let top = project(h, [x, PAD]).unwrap();
    let bottom = project(h, [x, PAD + CARD_H]).unwrap();
    bottom[1] - top[1]
}

fn turned(turn: Perspective) -> (RgbaImage, [f32; 9]) {
    let (mut scene, _) = scene(Wrap::None);
    let card = scene.card;
    scene.sim.world().insert(card, turn);
    let image = render(&mut scene, 1.0);
    (image, turn.homography(card_rect()))
}

#[test]
fn a_flat_card_draws_where_it_is_laid_out() {
    let (image, _) = turned(Perspective::FLAT);
    assert_eq!(column_span(&image, 180), Some((80, 179)));
    assert_eq!(row_span(&image, 130, green), Some((130, 149)));
}

#[test]
fn rotate_y_grows_the_near_edge_and_shrinks_the_far_one() {
    for degrees in [20.0_f32, 40.0, 60.0, -35.0] {
        let turn = Perspective::rotate_y(degrees.to_radians());
        let (image, h) = turned(turn);
        // The pivot column keeps the card's height.
        let (top, bottom) = column_span(&image, 180).expect("pivot column drawn");
        assert!(
            top.abs_diff(80) <= 1 && bottom.abs_diff(179) <= 1,
            "{degrees}°: pivot column spans {top}..{bottom}"
        );
        // Columns near the left and right ends of the drawn card.
        let left = project(h, [PAD + 8.0, PAD + CARD_H / 2.0]).unwrap()[0];
        let right = project(h, [PAD + CARD_W - 8.0, PAD + CARD_H / 2.0]).unwrap()[0];
        let measure = |x: f32, local: f32| {
            let (t, b) = column_span(&image, x.round() as u32).expect("edge column drawn");
            let got = (b - t + 1) as f32;
            let want = height_at(h, local);
            assert!(
                (got - want).abs() <= 2.0,
                "{degrees}°: column {x} is {got} tall, the homography says {want}"
            );
            got
        };
        let near_left = measure(left, PAD + 8.0);
        let near_right = measure(right, PAD + CARD_W - 8.0);
        // Positive turns the right edge away: the left is the near edge.
        let (near, far) = if degrees > 0.0 {
            (near_left, near_right)
        } else {
            (near_right, near_left)
        };
        assert!(
            near > CARD_H + 1.0 && far < CARD_H - 1.0,
            "{degrees}°: near {near}, far {far}"
        );
    }
}

#[test]
fn rotate_x_grows_the_near_edge_and_shrinks_the_far_one() {
    for degrees in [30.0_f32, 55.0, -45.0] {
        let turn = Perspective::rotate_x(degrees.to_radians());
        let (image, h) = turned(turn);
        let width_at = |y: f32| {
            let l = project(h, [PAD, y]).unwrap();
            let r = project(h, [PAD + CARD_W, y]).unwrap();
            (r[0] - l[0], l[1])
        };
        for local in [PAD + 6.0, PAD + CARD_H - 6.0] {
            let (want, sy) = width_at(local);
            let (l, r) = row_span(&image, sy.round() as u32, lit).expect("row drawn");
            let got = (r - l + 1) as f32;
            assert!(
                (got - want).abs() <= 2.0,
                "{degrees}°: row {sy} is {got} wide, the homography says {want}"
            );
        }
        // Positive tips the top away: the top edge is the narrower one.
        let (top, _) = width_at(PAD);
        let (bottom, _) = width_at(PAD + CARD_H);
        assert_eq!(top < bottom, degrees > 0.0, "{degrees}°");
        // The pivot row keeps the card's width.
        let (l, r) = row_span(&image, 130, lit).unwrap();
        assert!(l.abs_diff(80) <= 1 && r.abs_diff(279) <= 1, "{l}..{r}");
    }
}

#[test]
fn content_inside_the_sheet_follows_the_plane_not_an_affine_split() {
    // The green stripe sits at local x 130..150. Under a strong turn its
    // drawn position along a row away from the diagonal differs by several
    // pixels between the plane and an affine split of the quad.
    let turn = Perspective::rotate_y(55f32.to_radians()).with_distance(500.0);
    let (image, h) = turned(turn);
    for local_y in [PAD + 15.0, PAD + CARD_H - 15.0] {
        let a = project(h, [PAD + BAND, local_y]).unwrap();
        let b = project(h, [PAD + BAND + STRIPE, local_y]).unwrap();
        let y = ((a[1] + b[1]) * 0.5).round() as u32;
        let (l, r) = row_span(&image, y, green).expect("stripe drawn");
        assert!(
            (l as f32 - a[0]).abs() <= 1.5 && (r as f32 + 1.0 - b[0]).abs() <= 1.5,
            "row {y}: stripe at {l}..{r}, the plane puts it at {}..{}",
            a[0],
            b[0]
        );
    }
}

#[test]
fn a_hidden_backface_turned_away_draws_nothing() {
    let away = Perspective::rotate_y(120f32.to_radians());
    let (shown, _) = turned(away);
    assert!(lit_count(&shown) > 2000, "a visible backface still draws");
    let (hidden, _) = turned(away.with_backface(Backface::Hidden));
    assert_eq!(lit_count(&hidden), 0, "the hidden backface drew");
    let (front, _) = turned(Perspective::rotate_y(0.5).with_backface(Backface::Hidden));
    assert!(
        lit_count(&front) > 2000,
        "a hidden backface facing the viewer draws"
    );
}

#[test]
fn a_visible_backface_draws_mirrored() {
    let (image, _) = turned(Perspective::rotate_y(160f32.to_radians()));
    // Seen from behind the blue band is on the right.
    let (l, r) = row_span(&image, 130, lit).expect("drawn");
    let blue_at = |x: u32| {
        let p = pixel(&image, x, 130);
        p[2] > 160 && p[0] < 100
    };
    assert!(blue_at(r - 3) && !blue_at(l + 3), "{l}..{r}");
}

#[test]
fn a_sheet_that_crosses_the_viewer_is_cut_not_wrapped() {
    // Seen from 80 points, the right half of a 200-wide card turned -70°
    // comes toward the viewer by up to 94 points: its edge is behind them.
    let turn = Perspective::rotate_y(-70f32.to_radians()).with_distance(80.0);
    let h = turn.homography(card_rect());
    assert!(
        project(h, [PAD + CARD_W, PAD]).is_none(),
        "the right edge must be behind the viewer for this test"
    );
    let left = project(h, [PAD, PAD]).unwrap()[0];
    let (image, _) = turned(turn);
    // The part in front draws, out to the window's right edge; nothing
    // wraps around past the card's own left edge.
    assert!(
        lit_count(&image) > 500,
        "the part in front of the viewer draws"
    );
    assert!(
        lit(pixel(&image, W - 1, 130)),
        "the near part reaches the edge"
    );
    for y in 0..H {
        for x in 0..(left as u32).saturating_sub(3) {
            assert!(!lit(pixel(&image, x, y)), "wrapped geometry at {x},{y}");
        }
    }
}

#[test]
fn a_turned_card_inside_a_scaled_parent_composes_both() {
    let (mut scene, wrapper) = scene(Wrap::Full);
    let wrapper = wrapper.unwrap();
    let card = scene.card;
    let turn = Perspective::rotate_y(40f32.to_radians());
    let scale = Transform::scale(0.75);
    let w = scene.sim.world();
    w.insert(card, turn);
    w.insert(wrapper, scale);
    let image = render(&mut scene, 1.0);
    let outer = scale.matrix(window_rect());
    let outer = [
        outer[0], outer[2], outer[4], outer[1], outer[3], outer[5], 0.0, 0.0, 1.0,
    ];
    let h = mul(outer, turn.homography(card_rect()));
    for local in [PAD + 8.0, PAD + CARD_W / 2.0, PAD + CARD_W - 8.0] {
        let x = project(h, [local, PAD + CARD_H / 2.0]).unwrap()[0];
        let (t, b) = column_span(&image, x.round() as u32).expect("drawn");
        let got = (b - t + 1) as f32;
        let want = height_at(h, local);
        assert!((got - want).abs() <= 2.0, "column {x}: {got} vs {want}");
    }
}

#[test]
fn a_turned_card_inside_a_turned_parent_composes_both() {
    let (mut scene, wrapper) = scene(Wrap::Full);
    let wrapper = wrapper.unwrap();
    let card = scene.card;
    let inner = Perspective::rotate_y(35f32.to_radians());
    let outer = Perspective::rotate_x(30f32.to_radians());
    let w = scene.sim.world();
    w.insert(card, inner);
    w.insert(wrapper, outer);
    let image = render(&mut scene, 1.0);
    let h = mul(
        outer.homography(window_rect()),
        inner.homography(card_rect()),
    );
    for local in [PAD + 10.0, PAD + CARD_W - 10.0] {
        let p = project(h, [local, PAD + CARD_H / 2.0]).unwrap();
        let (t, b) = column_span(&image, p[0].round() as u32).expect("drawn");
        let got = (b - t + 1) as f32;
        let want = height_at(h, local);
        assert!(
            (got - want).abs() <= 2.0,
            "column {}: {got} vs {want}",
            p[0]
        );
    }
    // Each turn alone would leave the composed corners elsewhere.
    let alone = inner.homography(card_rect());
    let a = project(alone, [PAD + CARD_W, PAD]).unwrap();
    let b = project(h, [PAD + CARD_W, PAD]).unwrap();
    assert!((a[1] - b[1]).abs() > 3.0);
}

#[test]
fn a_turned_card_is_cut_by_its_parents_clip() {
    let (mut scene, _) = scene(Wrap::Tight);
    let card = scene.card;
    // Turned, the near (left) edge grows past the parent's box, which
    // clips its children.
    let turn = Perspective::rotate_y(50f32.to_radians());
    scene.sim.world().insert(card, turn);
    let image = render(&mut scene, 1.0);
    let h = turn.homography(card_rect());
    let x = project(h, [PAD + 4.0, PAD]).unwrap()[0].round() as u32 + 1;
    let (t, b) = column_span(&image, x).expect("drawn");
    assert!(
        t >= 80 && b <= 179,
        "the parent's clip let the turned card out: {t}..{b}"
    );
    // Without the clip the near edge is taller than the parent.
    let (image, _) = turned(turn);
    let (t, b) = column_span(&image, x).expect("drawn");
    assert!(t < 79 && b > 180, "{t}..{b}");
}

#[test]
fn opacity_on_a_turned_group_fades_the_sheet_once() {
    let faded = |turn: Perspective| {
        let (mut scene, _) = scene(Wrap::None);
        let card = scene.card;
        let w = scene.sim.world();
        w.insert(card, turn);
        w.insert(card, Opacity(0.5));
        render(&mut scene, 1.0)
    };
    let flat = pixel(&faded(Perspective::FLAT), 230, 130);
    let turned = pixel(&faded(Perspective::rotate_y(30f32.to_radians())), 230, 130);
    // The same half-faded red as the flat card, not faded twice or opaque.
    assert!(flat[0] > 100 && flat[0] < 230, "flat {flat:?}");
    assert!(
        (turned[0] as i32 - flat[0] as i32).abs() <= 3 && turned[1] < 10 && turned[2] < 10,
        "turned {turned:?}, flat {flat:?}"
    );
}

#[test]
fn a_turned_card_draws_at_the_device_scale() {
    let (mut scene, _) = scene(Wrap::None);
    let card = scene.card;
    let turn = Perspective::rotate_y(40f32.to_radians());
    scene.sim.world().insert(card, turn);
    let image = render(&mut scene, 2.0);
    let h = turn.homography(card_rect());
    let local = PAD + 8.0;
    let x = project(h, [local, PAD + CARD_H / 2.0]).unwrap()[0] * 2.0;
    let (t, b) = column_span(&image, x.round() as u32).expect("drawn");
    let got = (b - t + 1) as f32;
    let want = height_at(h, local) * 2.0;
    assert!((got - want).abs() <= 3.0, "{got} vs {want}");
}

#[test]
fn a_turned_card_wider_than_the_window_keeps_what_its_map_brings_in() {
    // A 400-wide card from x 80 runs past the 360-wide window in layout.
    // Scaled down about its center and turned, its right end lands
    // inside the window, so the layer must keep local content beyond the
    // window edge.
    let mut sim = Sim::new();
    let w = sim.world();
    w.insert_resource(Viewport::new(W as f32, H as f32));
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: PAD,
            ..Layout::column()
        },
        PAGE,
    ));
    let card = w.spawn((
        Layout {
            width: Size::Px(400.0),
            height: Size::Px(CARD_H),
            ..Layout::row()
        },
        RED,
    ));
    set_parent(w, card, root);
    let turn = Perspective::rotate_y(35f32.to_radians());
    let scale = Transform::scale(0.4);
    w.insert(card, turn);
    w.insert(card, scale);
    let mut scene = Scene { sim, card };
    let image = render(&mut scene, 1.0);
    let rect = *scene.sim.world().get::<Rect>(card).unwrap();
    assert!(
        rect.x + rect.w > W as f32,
        "laid out past the window: {rect:?}"
    );
    let m = scale.matrix(rect);
    let h = mul(
        [m[0], m[2], m[4], m[1], m[3], m[5], 0.0, 0.0, 1.0],
        turn.homography(rect),
    );
    let right = project(h, [rect.x + rect.w, rect.y + rect.h / 2.0]).unwrap()[0];
    assert!(
        right < W as f32 - 5.0,
        "the right end must land inside: {right}"
    );
    let (_, r) = row_span(&image, 130, lit).expect("drawn");
    assert!(
        (r as f32 + 1.0 - right).abs() <= 1.5,
        "the card ends at {r}, its map puts the end at {right}"
    );
}

#[test]
fn a_wipe_on_a_turned_card_turns_with_it() {
    // Blinds cut in layer space before the composite, so the slat edges sit
    // where the turn puts the card's local slat lines, not where a flat
    // wipe of the screen would.
    use rndr_core::filter::{Wipe, WipePattern};
    let turn = Perspective::rotate_y(50f32.to_radians()).with_distance(500.0);
    let (mut scene, _) = scene(Wrap::None);
    let card = scene.card;
    let w = scene.sim.world();
    w.insert(card, turn);
    w.insert(
        card,
        Wipe {
            pattern: WipePattern::Blinds {
                count: 4,
                angle: 0.0,
            },
            amount: 0.5,
            softness: 0.0,
        },
    );
    let image = render(&mut scene, 1.0);
    let h = turn.homography(card_rect());
    let y = PAD + CARD_H / 2.0;
    // Lit/unlit changes along the middle row, inside the drawn card.
    let left = project(h, [PAD, y]).unwrap()[0];
    let right = project(h, [PAD + CARD_W, y]).unwrap()[0];
    let row = y.round() as u32;
    let edges: Vec<f32> = ((left.ceil() as u32 + 2)..(right.floor() as u32 - 2))
        .filter(|&x| lit(pixel(&image, x, row)) != lit(pixel(&image, x + 1, row)))
        .map(|x| x as f32 + 1.0)
        .collect();
    // Slat edges are the local lines every 25 points: four slats, each half cut.
    let lines: Vec<f32> = (1..8)
        .map(|k| project(h, [PAD + 25.0 * k as f32, y]).unwrap()[0])
        .collect();
    assert!(
        edges.len() >= 6,
        "expected the slat edges, found {edges:?} (lines {lines:?})"
    );
    for e in &edges {
        assert!(
            lines.iter().any(|l| (l - e).abs() <= 1.5),
            "a slat edge at {e} is not on a turned slat line {lines:?}"
        );
    }
    // A flat, screen-space cut would put them evenly apart; the turned ones
    // narrow toward the far edge.
    let first = lines[1] - lines[0];
    let last = lines[6] - lines[5];
    assert!(first > last + 3.0, "{first} vs {last}");
}
