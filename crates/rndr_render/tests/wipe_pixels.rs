//! Pixels for `Wipe`: every pattern's share and key pixels at a few amounts,
//! its antialiased and soft edges, its anchor on the node under offset,
//! scale and transform, and its combination with `Dissolve`.
//!
//! Set `RNDR_WIPE_SHEET=path.png` to also write a contact sheet of every
//! pattern at 0.25, 0.5 and 0.75 on a card with text.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

use rndr_core::filter::{Dissolve, Wipe, WipePattern};
use rndr_core::{
    set_parent, Absolute, Color, Entity, Label, Layout, Radius, Shadow, Shadows, Sim, Size,
    Viewport,
};
use rndr_render::{encode_png, Exporter, RgbaImage};

const PAGE: Color = Color::rgb(0.0, 0.0, 0.0);
/// Where the 100×100 node sits, so a pattern read in screen space instead of
/// node space lands in the wrong place.
const LEFT: f32 = 27.0;
const TOP: f32 = 13.0;

/// A red 100×100 node at (LEFT, TOP) on a black 140×130 page, drawn at
/// `scale` device pixels per point, after `content` has decorated it.
fn render_at(scale: f32, content: impl FnOnce(&mut Sim, Entity)) -> RgbaImage {
    render_sized(scale, [100.0, 100.0], content)
}

/// As [`render_at`], with the node `size` points large.
fn render_sized(scale: f32, size: [f32; 2], content: impl FnOnce(&mut Sim, Entity)) -> RgbaImage {
    let mut sim = Sim::new();
    sim.world().insert_resource(Viewport::new(140.0, 130.0));
    let root = sim.world().spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        PAGE,
    ));
    let node = sim.world().spawn((
        Layout {
            width: Size::Px(size[0]),
            height: Size::Px(size[1]),
            ..Layout::column()
        },
        Absolute {
            left: Some(LEFT),
            top: Some(TOP),
            ..Absolute::default()
        },
        Color::rgb(1.0, 0.0, 0.0),
    ));
    set_parent(sim.world(), node, root);
    content(&mut sim, node);
    sim.update();
    let mut exporter = Exporter::new().expect("graphics adapter");
    let frame = rndr_paint::frame(&mut sim.app);
    let (w, h) = ((140.0 * scale) as u32, (130.0 * scale) as u32);
    exporter
        .render_frame(Some(sim.world()), &frame, w, h, scale)
        .expect("render")
}

fn render(content: impl FnOnce(&mut Sim, Entity)) -> RgbaImage {
    render_at(1.0, content)
}

fn wiped(pattern: WipePattern, amount: f32, softness: f32) -> RgbaImage {
    render(|s, n| {
        s.world().insert(
            n,
            Wipe {
                pattern,
                amount,
                softness,
            },
        )
    })
}

fn red_at(image: &RgbaImage, x: u32, y: u32) -> u8 {
    image.rgba[((y * image.width + x) * 4) as usize]
}

/// Red at node-local point (x, y), read at the image's own scale.
fn red(image: &RgbaImage, x: f32, y: f32) -> u8 {
    let scale = image.width as f32 / 140.0;
    red_at(
        image,
        ((LEFT + x) * scale) as u32,
        ((TOP + y) * scale) as u32,
    )
}

/// Share of the node's pixels still mostly red.
fn kept(image: &RgbaImage) -> f32 {
    let scale = image.width as f32 / 140.0;
    let (x0, y0) = ((LEFT * scale) as u32, (TOP * scale) as u32);
    let side = (100.0 * scale) as u32;
    let mut red = 0;
    for y in y0..y0 + side {
        for x in x0..x0 + side {
            if red_at(image, x, y) > 127 {
                red += 1;
            }
        }
    }
    red as f32 / (side * side) as f32
}

/// Pixels on the page outside the node that are not black.
fn spill(image: &RgbaImage) -> usize {
    let scale = image.width as f32 / 140.0;
    let inside = |x: u32, y: u32| {
        let (x, y) = (x as f32 / scale, y as f32 / scale);
        (LEFT - 1.0..LEFT + 101.0).contains(&x) && (TOP - 1.0..TOP + 101.0).contains(&y)
    };
    (0..image.height)
        .flat_map(|y| (0..image.width).map(move |x| (x, y)))
        .filter(|&(x, y)| !inside(x, y) && red_at(image, x, y) > 8)
        .count()
}

fn in_out(image: &RgbaImage, what: &str, ins: &[(f32, f32)], outs: &[(f32, f32)]) {
    for &(x, y) in ins {
        let r = red(image, x, y);
        assert!(r > 200, "{what}: ({x}, {y}) should be kept, red {r}");
    }
    for &(x, y) in outs {
        let r = red(image, x, y);
        assert!(r < 40, "{what}: ({x}, {y}) should be cut, red {r}");
    }
}

/// `pattern` at 0 is whole, near 1 is gone, and at 0.5 keeps `half` of the
/// node, within `tol`.
fn ends_and_middle(pattern: WipePattern, half: f32, tol: f32) -> RgbaImage {
    let whole = kept(&wiped(pattern, 0.0, 0.0));
    assert!(whole > 0.999, "{pattern:?} at 0: {whole}");
    let gone = kept(&wiped(pattern, 0.999, 0.0));
    assert!(gone < 0.02, "{pattern:?} at 0.999: {gone}");
    let image = wiped(pattern, 0.5, 0.0);
    let mid = kept(&image);
    assert!(
        (mid - half).abs() <= tol,
        "{pattern:?} at 0.5 keeps {mid}, want {half}"
    );
    assert_eq!(spill(&image), 0, "{pattern:?} drew off the node");
    image
}

/// Every pattern near each end of the wipe, on square and odd-sized nodes,
/// with and without softness, at 1x and 2x: each pixel of the node is whole
/// or gone to within 1/255, with no hairline seam or leftover dot.
#[test]
fn near_either_end_every_pattern_is_exactly_whole_or_gone() {
    let patterns = [
        WipePattern::Linear { angle: 0.3 },
        WipePattern::Blinds {
            count: 4,
            angle: 0.0,
        },
        WipePattern::Blinds {
            count: 7,
            angle: 1.1,
        },
        WipePattern::Barn { vertical: true },
        WipePattern::Barn { vertical: false },
        WipePattern::Iris,
        WipePattern::Clock,
        WipePattern::Checker { cells: 4 },
        WipePattern::Checker { cells: 1 },
    ];
    for size in [[100.0, 100.0], [101.0, 77.0]] {
        for scale in [1.0, 2.0] {
            for softness in [0.0, 1.0] {
                for pattern in patterns {
                    for (amount, want) in [(0.001, 255u8), (0.999, 0u8)] {
                        let image = render_sized(scale, size, |s, n| {
                            s.world().insert(
                                n,
                                Wipe {
                                    pattern,
                                    amount,
                                    softness,
                                },
                            )
                        });
                        let (x0, y0) = ((LEFT * scale) as u32, (TOP * scale) as u32);
                        let (w, h) = ((size[0] * scale) as u32, (size[1] * scale) as u32);
                        let off = (y0..y0 + h)
                            .flat_map(|y| (x0..x0 + w).map(move |x| (x, y)))
                            .filter(|&(x, y)| red_at(&image, x, y).abs_diff(want) > 1)
                            .collect::<Vec<_>>();
                        assert!(
                            off.is_empty(),
                            "{pattern:?} at {amount}, {size:?} at {scale}x, softness \
                             {softness}: {} pixels off, first {:?} red {}",
                            off.len(),
                            off[0],
                            red_at(&image, off[0].0, off[0].1)
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn linear_cuts_along_its_angle() {
    let right = ends_and_middle(WipePattern::Linear { angle: 0.0 }, 0.5, 0.02);
    in_out(
        &right,
        "rightward",
        &[(60.0, 50.0), (95.0, 5.0)],
        &[(40.0, 50.0), (5.0, 95.0)],
    );
    let down = ends_and_middle(WipePattern::Linear { angle: FRAC_PI_2 }, 0.5, 0.02);
    in_out(
        &down,
        "downward",
        &[(50.0, 60.0), (5.0, 95.0)],
        &[(50.0, 40.0), (95.0, 5.0)],
    );
    // Diagonal: the top-left corner leaves first.
    let diag = ends_and_middle(WipePattern::Linear { angle: FRAC_PI_4 }, 0.5, 0.02);
    in_out(
        &diag,
        "diagonal",
        &[(70.0, 70.0), (95.0, 5.0)],
        &[(30.0, 30.0)],
    );
    let quarter = kept(&wiped(WipePattern::Linear { angle: 0.0 }, 0.25, 0.0));
    assert!((quarter - 0.75).abs() < 0.02, "a quarter cut: {quarter}");
}

#[test]
fn blinds_close_every_slat_from_its_leading_side() {
    let pattern = WipePattern::Blinds {
        count: 4,
        angle: 0.0,
    };
    let image = ends_and_middle(pattern, 0.5, 0.03);
    // 25-point slats, each cut 12.5 points from its left side.
    in_out(
        &image,
        "blinds",
        &[(20.0, 50.0), (45.0, 10.0), (70.0, 90.0), (95.0, 50.0)],
        &[(5.0, 50.0), (30.0, 10.0), (55.0, 90.0), (80.0, 50.0)],
    );
    let across = wiped(
        WipePattern::Blinds {
            count: 4,
            angle: FRAC_PI_2,
        },
        0.5,
        0.0,
    );
    in_out(&across, "blinds down", &[(50.0, 20.0)], &[(50.0, 5.0)]);
}

#[test]
fn barn_doors_close_onto_the_middle_line() {
    let vertical = ends_and_middle(WipePattern::Barn { vertical: true }, 0.5, 0.02);
    in_out(
        &vertical,
        "vertical",
        &[(50.0, 5.0), (30.0, 50.0), (70.0, 95.0)],
        &[(10.0, 50.0), (90.0, 50.0)],
    );
    let horizontal = ends_and_middle(WipePattern::Barn { vertical: false }, 0.5, 0.02);
    in_out(
        &horizontal,
        "horizontal",
        &[(5.0, 50.0), (95.0, 30.0)],
        &[(50.0, 10.0), (50.0, 90.0)],
    );
}

#[test]
fn iris_closes_on_the_centre() {
    // Radius halves from the half-diagonal: pi * 35.36^2 / 100^2 kept.
    let image = ends_and_middle(WipePattern::Iris, 0.393, 0.02);
    in_out(
        &image,
        "iris",
        &[(50.0, 50.0), (50.0, 20.0), (25.0, 50.0)],
        &[(5.0, 5.0), (95.0, 95.0), (50.0, 10.0)],
    );
}

#[test]
fn clock_sweeps_clockwise_from_twelve() {
    let half = ends_and_middle(WipePattern::Clock, 0.5, 0.02);
    in_out(
        &half,
        "half",
        &[(25.0, 50.0), (10.0, 90.0)],
        &[(75.0, 50.0), (90.0, 10.0)],
    );
    let quarter = wiped(WipePattern::Clock, 0.25, 0.0);
    assert!((kept(&quarter) - 0.75).abs() < 0.02);
    in_out(
        &quarter,
        "quarter",
        &[(25.0, 25.0), (75.0, 75.0), (25.0, 75.0)],
        &[(75.0, 25.0)],
    );
}

#[test]
fn checker_closes_one_colour_of_squares_then_the_other() {
    let pattern = WipePattern::Checker { cells: 4 };
    let image = ends_and_middle(pattern, 0.5, 0.15);
    // Halfway, the first colour's squares (even x + y) have closed, the
    // bottom-right one, last of them, down to its centre; the other
    // colour's squares have barely begun.
    in_out(
        &image,
        "checker",
        &[
            (37.5, 12.5),
            (12.5, 37.5),
            (87.5, 62.5),
            (60.0, 80.0),
            (87.5, 87.5),
        ],
        &[
            (12.5, 12.5),
            (62.5, 12.5),
            (37.5, 37.5),
            (87.5, 80.0),
            (80.0, 95.0),
        ],
    );
    let shares: Vec<f32> = [0.25, 0.5, 0.75]
        .map(|a| kept(&wiped(pattern, a, 0.0)))
        .into();
    assert!(
        shares[0] > shares[1] && shares[1] > shares[2],
        "closes steadily: {shares:?}"
    );
    // A single square closes over the whole wipe.
    let one = kept(&wiped(WipePattern::Checker { cells: 1 }, 0.5, 0.0));
    assert!(
        (one - 0.25).abs() < 0.03,
        "one square halved each way: {one}"
    );
}

/// Pixels in row `y` strictly between cut and kept.
fn partial_in_row(image: &RgbaImage, y: f32) -> usize {
    (0..100)
        .filter(|&x| (24..232).contains(&red(image, x as f32 + 0.5, y)))
        .count()
}

#[test]
fn a_hard_edge_is_antialiased_and_softness_widens_it() {
    // A steep line crosses each row at a different sub-pixel offset; with
    // antialiasing some rows land between pixels and are part covered.
    let steep = WipePattern::Linear { angle: 0.1 };
    let hard = wiped(steep, 0.5, 0.0);
    let partial: usize = (0..100)
        .map(|y| partial_in_row(&hard, y as f32 + 0.5))
        .sum();
    assert!(partial >= 30, "antialiased rows: {partial}");
    assert!(
        (0..100).all(|y| partial_in_row(&hard, y as f32 + 0.5) <= 2),
        "a hard edge stays about a pixel wide"
    );
    let soft = wiped(WipePattern::Linear { angle: 0.0 }, 0.5, 12.0);
    let width = partial_in_row(&soft, 50.0);
    assert!((8..=14).contains(&width), "12-point soft edge: {width}");
}

#[test]
fn wipe_is_anchored_to_the_node_in_points_at_any_scale() {
    let pattern = WipePattern::Blinds {
        count: 4,
        angle: 0.0,
    };
    let wipe = Wipe {
        pattern,
        amount: 0.5,
        softness: 0.0,
    };
    let one = render_at(1.0, |s, n| s.world().insert(n, wipe));
    let two = render_at(2.0, |s, n| s.world().insert(n, wipe));
    let (a, b) = (kept(&one), kept(&two));
    assert!((a - b).abs() < 0.02, "same share at 1x {a} and 2x {b}");
    for x in [5.0, 20.0, 30.0, 45.0, 55.0, 70.0, 80.0, 95.0] {
        let (a, b) = (red(&one, x, 50.0) > 127, red(&two, x, 50.0) > 127);
        assert_eq!(a, b, "slat at x = {x}");
    }
    // At 2x the hard edge is still about one device pixel wide.
    assert!(partial_in_row(&two, 50.0) <= 1);
}

#[test]
fn wipe_stays_on_the_node_when_more_than_the_node_is_drawn() {
    // A hard blue shadow up and to the left widens what the layer draws, so
    // the filter region no longer starts at the node.
    let wipe = Wipe {
        pattern: WipePattern::Linear { angle: 0.0 },
        amount: 0.5,
        softness: 0.0,
    };
    for scale in [1.0, 2.0] {
        let image = render_at(scale, |s, n| {
            s.world().insert(n, wipe);
            s.world().insert(
                n,
                Shadows(vec![Shadow {
                    offset: [-20.0, -10.0],
                    blur: 0.0,
                    spread: 0.0,
                    color: Color::rgb(0.0, 0.0, 1.0),
                    inset: false,
                }]),
            );
        });
        in_out(
            &image,
            "shadowed",
            &[(53.0, 50.0), (95.0, 95.0)],
            &[(47.0, 50.0), (5.0, 95.0)],
        );
    }
}

#[test]
fn wipe_moves_and_scales_with_the_nodes_transform() {
    let wipe = Wipe::new(WipePattern::Barn { vertical: true }, 0.5);
    let image = render(|s, n| {
        s.world().insert(n, wipe);
        s.world().insert(
            n,
            rndr_core::Transform {
                translate: [-10.0, 5.0],
                scale: [0.5, 0.5],
                ..rndr_core::Transform::IDENTITY
            },
        );
    });
    // Halved about the centre (50, 50) and moved: the node now covers
    // local 15..65 by 30..80, and the doors leave the middle 25 points.
    let scaled = |x: f32, y: f32| (15.0 + x * 0.5, 30.0 + y * 0.5);
    in_out(
        &image,
        "transformed",
        &[scaled(50.0, 50.0), scaled(30.0, 10.0), scaled(70.0, 90.0)],
        &[scaled(10.0, 50.0), scaled(90.0, 50.0), (80.0, 50.0)],
    );
    let share = kept(&image);
    assert!((share - 0.125).abs() < 0.02, "half of a quarter: {share}");
}

#[test]
fn wipe_and_dissolve_combine() {
    let image = render(|s, n| {
        s.world()
            .insert(n, Wipe::new(WipePattern::Linear { angle: 0.0 }, 0.5));
        s.world().insert(n, Dissolve(0.5));
    });
    let share = kept(&image);
    assert!((0.17..=0.33).contains(&share), "about a quarter: {share}");
    // The wiped half is empty whatever the dissolve kept.
    for y in (2..98).step_by(4) {
        for x in (2..46).step_by(4) {
            assert!(red(&image, x as f32, y as f32) < 40, "({x}, {y})");
        }
    }
}

/// Contact sheet: six patterns down, 0.25, 0.5 and 0.75 across, on a card
/// with a title, body text and a shadow.
#[test]
fn contact_sheet() {
    let Ok(path) = std::env::var("RNDR_WIPE_SHEET") else {
        return;
    };
    let patterns = [
        ("Linear", WipePattern::Linear { angle: 0.35 }),
        (
            "Blinds",
            WipePattern::Blinds {
                count: 6,
                angle: FRAC_PI_2,
            },
        ),
        ("Barn", WipePattern::Barn { vertical: true }),
        ("Iris", WipePattern::Iris),
        ("Clock", WipePattern::Clock),
        ("Checker", WipePattern::Checker { cells: 5 }),
    ];
    let amounts = [0.25, 0.5, 0.75];
    let (cw, ch, gap) = (200.0, 132.0, 24.0);
    let width = gap + amounts.len() as f32 * (cw + gap);
    let height = gap + patterns.len() as f32 * (ch + gap);
    let mut sim = Sim::new();
    sim.world().insert_resource(Viewport::new(width, height));
    let root = sim.world().spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Color::rgb(0.93, 0.94, 0.96),
    ));
    for (row, (name, pattern)) in patterns.iter().enumerate() {
        for (col, amount) in amounts.iter().enumerate() {
            let card = sim.world().spawn((
                Layout {
                    width: Size::Px(cw),
                    height: Size::Px(ch),
                    padding: 14.0,
                    gap: 8.0,
                    ..Layout::column()
                },
                Absolute {
                    left: Some(gap + col as f32 * (cw + gap)),
                    top: Some(gap + row as f32 * (ch + gap)),
                    ..Absolute::default()
                },
                Color::rgb(1.0, 1.0, 1.0),
                Radius(14.0),
                Shadows(vec![Shadow::drop(
                    6.0,
                    18.0,
                    Color::rgba(0.1, 0.12, 0.2, 0.18),
                )]),
                Wipe {
                    pattern: *pattern,
                    amount: *amount,
                    softness: 1.0,
                },
            ));
            set_parent(sim.world(), card, root);
            let accent = sim.world().spawn((
                Layout {
                    width: Size::Fill,
                    height: Size::Px(40.0),
                    ..Layout::column()
                },
                Color::rgb(0.2, 0.42, 0.95),
                Radius(8.0),
            ));
            set_parent(sim.world(), accent, card);
            for (text, color) in [
                (format!("{name}  {amount:.2}"), Color::rgb(0.08, 0.09, 0.12)),
                ("Quarterly review".to_string(), Color::rgb(0.35, 0.37, 0.42)),
                ("Revenue up 12%".to_string(), Color::rgb(0.35, 0.37, 0.42)),
            ] {
                let line = sim
                    .world()
                    .spawn((Layout::column(), Label::new(text).with_color(color)));
                set_parent(sim.world(), line, card);
            }
        }
    }
    sim.update();
    let mut exporter = Exporter::new().expect("graphics adapter");
    let frame = rndr_paint::frame(&mut sim.app);
    let image = exporter
        .render_frame(
            Some(sim.world()),
            &frame,
            (width * 2.0) as u32,
            (height * 2.0) as u32,
            2.0,
        )
        .expect("render");
    std::fs::write(&path, encode_png(&image).expect("png")).expect("write sheet");
}
