//! Little pictures for a HUD, which are the same at any size.

use rndr_core::{Color, Icon};
use rndr_paint::{Canvas, FillRule, Path, PathBuilder};

/// A little picture in one colour, such as a heart.
///
/// Any [`Icon`] of the user interface works too: `Sign::from(Icon::Lock)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Sign {
    /// A heart.
    Heart,
    /// A star.
    Star,
    /// A coin.
    Coin,
    /// A skull.
    Skull,
    /// A fist, for a punch.
    Fist,
    /// A boot, for a kick.
    Boot,
    /// Two arrows that go around, for a spin.
    Spin,
    /// A sword.
    Sword,
    /// A shield.
    Shield,
    /// A flame.
    Flame,
    /// A lightning bolt.
    Bolt,
    /// A snowflake.
    Snow,
    /// A crown.
    Crown,
    /// A bottle with something in it.
    Potion,
    /// A key.
    Key,
    /// A bomb.
    Bomb,
    /// A cross, for help and healing.
    Aid,
    /// Someone.
    Person,
    /// A flag.
    Flag,
    /// A clock.
    Clock,
    /// An exclamation mark.
    Alert,
    /// One of the user interface.
    Icon(Icon),
}

impl From<Icon> for Sign {
    fn from(icon: Icon) -> Self {
        Self::Icon(icon)
    }
}

impl Sign {
    /// Those that are painted, each with its name in a [`HudDesign`](super::HudDesign).
    pub(crate) const NAMED: [(&'static str, Self); 21] = [
        ("heart", Self::Heart),
        ("star", Self::Star),
        ("coin", Self::Coin),
        ("skull", Self::Skull),
        ("fist", Self::Fist),
        ("boot", Self::Boot),
        ("spin", Self::Spin),
        ("sword", Self::Sword),
        ("shield", Self::Shield),
        ("flame", Self::Flame),
        ("bolt", Self::Bolt),
        ("snow", Self::Snow),
        ("crown", Self::Crown),
        ("potion", Self::Potion),
        ("key", Self::Key),
        ("bomb", Self::Bomb),
        ("aid", Self::Aid),
        ("person", Self::Person),
        ("flag", Self::Flag),
        ("clock", Self::Clock),
        ("alert", Self::Alert),
    ];

    /// The one with this name.
    pub(crate) fn named(name: &str) -> Option<Self> {
        let mut all = Self::NAMED.into_iter();
        all.find(|(other, _)| *other == name).map(|(_, sign)| sign)
    }

    /// What it is made of, in a square of 24 by 24. Lines that cross cut holes, and what
    /// comes after a `|` is laid over what was before.
    ///
    /// `M`, `L`, `C` and `Z` are as in SVG. `O x y r` is a circle, `R x y w h r` a round
    /// box, `B x y x y w` a bar from one point to another, and `A x y r w from to` a part
    /// of a ring, in turns from the top.
    fn drawing(self) -> &'static str {
        match self {
            Self::Heart => "M 12 21 C 5 15.5 2 12 2 8 C 2 5 4.2 3 7 3 C 9 3 10.9 4 12 6 C 13.1 4 15 3 17 3 C 19.8 3 22 5 22 8 C 22 12 19 15.5 12 21 Z",
            Self::Star => "M 12 1.5 L 15.1 8.3 L 22.5 9.1 L 17 14.1 L 18.6 21.4 L 12 17.6 L 5.4 21.4 L 7 14.1 L 1.5 9.1 L 8.9 8.3 Z",
            Self::Coin => "O 12 12 10.5 O 12 12 8.6 | O 12 12 7.4 R 10.7 7.5 2.6 9 1",
            Self::Skull => "M 12 1.5 C 6.3 1.5 2.5 5.4 2.5 10.5 C 2.5 13.5 4 15.5 6.3 16.7 L 6.3 19.5 C 6.3 21 7.3 22 8.6 22 L 15.4 22 C 16.7 22 17.7 21 17.7 19.5 L 17.7 16.7 C 20 15.5 21.5 13.5 21.5 10.5 C 21.5 5.4 17.7 1.5 12 1.5 Z O 8 11 2.5 O 16 11 2.5 M 12 13.6 L 13.5 16.6 L 10.5 16.6 Z R 9.7 19 1.1 3 0.2 R 13.2 19 1.1 3 0.2",
            Self::Fist => "R 2.6 5.6 4.3 7.2 2 | R 7.4 4 4.3 8.8 2 | R 12.2 4 4.3 8.8 2 | R 17 5.4 4.3 7.4 2 | M 2.6 13.8 L 12.6 13.8 C 14.4 13.8 14.4 16.6 12.6 16.6 L 9 16.6 C 9 18 9.6 18.6 11 18.6 L 13 18.6 C 16.6 18.6 16.8 13.8 14.4 13.8 L 21.3 13.8 L 20.6 17.6 C 20 20.6 18.6 22 15.8 22 L 9 22 C 5.6 22 4 20.6 3.3 17.8 Z",
            Self::Boot => "M 8.5 1.5 L 15.5 1.5 L 15.5 11 C 15.5 12.6 16.4 13.4 18 13.9 L 20.6 14.7 C 22.1 15.2 22.8 16.2 22.8 17.8 L 22.8 18.6 L 7.6 18.6 L 7.6 13.5 C 7.6 9.5 9.3 7.5 8.5 1.5 Z | M 7.6 20 L 22.8 20 L 22.8 22.5 L 13.5 22.5 L 12.5 21.6 L 11.5 22.5 L 7.6 22.5 Z | R 2 6 4.4 1.7 0.8 | R 0.8 10 4.8 1.7 0.8 | R 2 14 3.6 1.7 0.8",
            Self::Spin => "A 12 12 9 3 0.06 0.42 | A 12 12 9 3 0.56 0.92 | M 11.6 0.4 L 11.6 9 L 5.6 4.6 Z | M 12.4 23.6 L 12.4 15 L 18.4 19.4 Z",
            Self::Sword => "M 22 2 L 21.4 6.6 L 10.6 17.4 L 6.6 13.4 L 17.4 2.6 Z | M 3.6 12.8 L 5.4 11 L 13 18.6 L 11.2 20.4 Z | M 6.2 17 L 7 17.8 L 4.4 20.4 L 3.6 19.6 Z | O 3.4 20.6 1.9",
            Self::Shield => "M 12 1.3 L 21 4.6 L 21 11 C 21 16.8 17.4 20.8 12 22.8 C 6.6 20.8 3 16.8 3 11 L 3 4.6 Z M 12 4.4 L 12 19.6 C 15.8 18 18.2 15 18.2 11 L 18.2 6.6 Z",
            Self::Flame => "M 12.8 0.8 C 13.6 5 20 8 20 14.6 C 20 19.8 16.4 23.2 12 23.2 C 7.6 23.2 4 19.8 4 15 C 4 11.4 6.4 9.4 7.2 7 C 8.6 8.6 9.2 10 9.4 11.4 C 11.6 9 13.2 5.2 12.8 0.8 Z M 12 21 C 14.2 21 15.7 19.4 15.7 17.4 C 15.7 15.4 13.6 14.6 12.9 12.6 C 11.2 14.6 8.5 15.4 8.5 17.8 C 8.5 19.7 9.9 21 12 21 Z",
            Self::Bolt => "M 14 0.8 L 3.6 13.6 L 10.4 13.6 L 8.4 23.2 L 20.4 9.2 L 12.8 9.2 Z",
            Self::Snow => "B 12 1.5 12 22.5 2.2 | B 2.9 6.75 21.1 17.25 2.2 | B 2.9 17.25 21.1 6.75 2.2 | B 12 6.2 15.2 3 1.8 | B 12 6.2 8.8 3 1.8 | B 12 17.8 15.2 21 1.8 | B 12 17.8 8.8 21 1.8 | B 7 9.1 6 4.8 1.8 | B 7 9.1 2.7 10.3 1.8 | B 17 14.9 18 19.2 1.8 | B 17 14.9 21.3 13.7 1.8 | B 7 14.9 6 19.2 1.8 | B 7 14.9 2.7 13.7 1.8 | B 17 9.1 18 4.8 1.8 | B 17 9.1 21.3 10.3 1.8",
            Self::Crown => "M 1.6 6.6 L 7.2 11.4 L 12 3.4 L 16.8 11.4 L 22.4 6.6 L 20 17.6 L 4 17.6 Z | R 4 19 16 2.8 0.8",
            Self::Potion => "R 8.2 1.2 7.6 2.6 1 | M 9.6 3.8 L 14.4 3.8 L 14.4 8.6 L 20.4 18.4 C 21.6 20.6 20.2 22.8 17.8 22.8 L 6.2 22.8 C 3.8 22.8 2.4 20.6 3.6 18.4 L 9.6 8.6 Z M 11.6 9.2 L 8 15 L 16 15 L 12.4 9.2 Z",
            Self::Key => "O 7.8 7.8 6.3 O 7 7 2.4 | M 12.8 10.6 L 22.4 20.2 L 22.4 22.6 L 19.4 22.6 L 19.4 20.4 L 17 20.4 L 17 18 L 14.8 18 L 10.6 12.8 Z",
            Self::Bomb => "O 10 14.6 8.4 A 10 14.6 5.8 1.8 0.72 0.92 | B 15.4 9 17.4 7 3.4 | B 17.2 6.8 19 5 1.6 | M 20.2 0.8 L 21 3.2 L 23.4 4 L 21 4.8 L 20.2 7.2 L 19.4 4.8 L 17 4 L 19.4 3.2 Z",
            Self::Aid => "M 8.7 2 L 15.3 2 L 15.3 8.7 L 22 8.7 L 22 15.3 L 15.3 15.3 L 15.3 22 L 8.7 22 L 8.7 15.3 L 2 15.3 L 2 8.7 L 8.7 8.7 Z",
            Self::Person => "O 12 7 5.4 | M 2 22.6 C 2 16.8 6.2 14 12 14 C 17.8 14 22 16.8 22 22.6 Z",
            Self::Flag => "R 3.4 1.4 2.6 21.4 1.2 | M 7.4 2.6 L 21.6 2.6 L 17.6 8.2 L 21.6 13.8 L 7.4 13.8 Z",
            Self::Clock => "O 12 12 10.6 O 12 12 8 | B 12 12.8 12 6.6 2.2 | B 11.4 12 16 14.4 2.2",
            Self::Alert => "M 9.8 2 L 14.2 2 L 13.4 14.6 L 10.6 14.6 Z | O 12 19.6 2.5",
            Self::Icon(_) => "",
        }
    }

    /// Paint it in a square of `size` whose middle is `at`. An icon of the user interface
    /// is text, and isn't painted here.
    pub(super) fn paint(self, canvas: &mut Canvas, at: [f32; 2], size: f32, color: Color) {
        let place = |x: f32, y: f32| {
            [
                at[0] + (x - 12.0) * size / 24.0,
                at[1] + (y - 12.0) * size / 24.0,
            ]
        };
        for piece in self.drawing().split('|').filter(|piece| !piece.is_empty()) {
            let mut path = Path::builder();
            draw(&mut path, piece, place, size / 24.0);
            canvas.fill(path.build(), color, FillRule::EvenOdd);
        }
    }
}

/// How many straight lines make a whole ring.
const STEPS: f32 = 48.0;

fn draw(path: &mut PathBuilder, drawing: &str, place: impl Fn(f32, f32) -> [f32; 2], scale: f32) {
    let mut words = drawing.split_whitespace();
    while let Some(word) = words.next() {
        let mut number = || {
            let word = words.next().unwrap_or_default();
            word.parse::<f32>().unwrap_or_default()
        };
        match word {
            "M" => drop(path.move_to(place(number(), number()))),
            "L" => drop(path.line_to(place(number(), number()))),
            "C" => {
                let [a, b, to] = std::array::from_fn(|_| place(number(), number()));
                path.cubic_to(a, b, to);
            }
            "O" => {
                let (x, y, r) = (number(), number(), number());
                round(path, place(x - r, y - r), [2.0 * r * scale; 2], r * scale);
            }
            "R" => {
                let (from, size) = (place(number(), number()), [number(), number()]);
                round(path, from, size.map(|v| v * scale), number() * scale);
            }
            "B" => {
                let [from, to] = [[number(), number()], [number(), number()]];
                let half = number() / 2.0;
                let (x, y) = (to[0] - from[0], to[1] - from[1]);
                let long = x.hypot(y).max(1e-3);
                let (x, y) = (-y / long * half, x / long * half);
                path.move_to(place(from[0] + x, from[1] + y));
                path.line_to(place(to[0] + x, to[1] + y));
                path.line_to(place(to[0] - x, to[1] - y));
                path.line_to(place(from[0] - x, from[1] - y));
                path.close();
            }
            "A" => {
                let ([x, y, r, wide], [from, to]) = (
                    std::array::from_fn(|_| number()),
                    std::array::from_fn(|_| number()),
                );
                let steps = ((to - from) * STEPS).ceil().max(1.0) as usize;
                let on = |r: f32, step: usize| {
                    let turn = from + (to - from) * step as f32 / steps as f32;
                    let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
                    place(x + sin * r, y - cos * r)
                };
                path.move_to(on(r + wide / 2.0, 0));
                for step in 1..=steps {
                    path.line_to(on(r + wide / 2.0, step));
                }
                for step in (0..=steps).rev() {
                    path.line_to(on(r - wide / 2.0, step));
                }
                path.close();
            }
            _ => drop(path.close()),
        }
    }
}

/// A box with round corners, which is a circle when they reach the middle.
fn round(path: &mut PathBuilder, [x, y]: [f32; 2], [w, h]: [f32; 2], r: f32) {
    /// How far the handles of a quarter of a circle reach.
    const HANDLE: f32 = 0.5523;
    let r = r.min(w / 2.0).min(h / 2.0);
    let near = r * (1.0 - HANDLE);
    path.move_to([x + r, y]);
    path.line_to([x + w - r, y]);
    path.cubic_to([x + w - near, y], [x + w, y + near], [x + w, y + r]);
    path.line_to([x + w, y + h - r]);
    path.cubic_to(
        [x + w, y + h - near],
        [x + w - near, y + h],
        [x + w - r, y + h],
    );
    path.line_to([x + r, y + h]);
    path.cubic_to([x + near, y + h], [x, y + h - near], [x, y + h - r]);
    path.line_to([x, y + r]);
    path.cubic_to([x, y + near], [x + near, y], [x + r, y]);
    path.close();
}
