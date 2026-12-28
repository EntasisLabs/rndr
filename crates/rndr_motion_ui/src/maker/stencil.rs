//! Outlines to start from.

use rndr_core::World;
use rndr_motion::{Corner, Make};
use rndr_paint::{Canvas, FillRule, Path};
use rndr_ui::{Token, UiTheme};

/// An outline to start from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stencil {
    /// A star with five points.
    Star,
    /// Four corners.
    Square,
    /// A circle.
    Round,
    /// A heart.
    Heart,
    /// An arrow that points up.
    Arrow,
    /// A sword, with its tip up.
    Sword,
    /// Half of a vase, to be spun.
    Vase,
    /// Half of a cup.
    Cup,
    /// Half of a tree.
    Tree,
    /// Half of a mushroom.
    Mushroom,
    /// Half of a chess piece.
    Pawn,
    /// A tyre, which is beside the middle.
    Ring,
}

const FLAT: [Stencil; 6] = [
    Stencil::Star,
    Stencil::Square,
    Stencil::Round,
    Stencil::Heart,
    Stencil::Arrow,
    Stencil::Sword,
];
const SPUN: [Stencil; 6] = [
    Stencil::Vase,
    Stencil::Cup,
    Stencil::Tree,
    Stencil::Mushroom,
    Stencil::Pawn,
    Stencil::Ring,
];

impl Stencil {
    /// Those that make sense for `make`.
    pub(crate) fn fitting(make: Make) -> &'static [Self] {
        match make {
            Make::Standing | Make::Lying => &FLAT,
            Make::Spun => &SPUN,
        }
    }

    /// What a new shape starts as.
    pub(crate) fn first(make: Make) -> Self {
        Self::fitting(make)[0]
    }

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Star => "Star",
            Self::Square => "Square",
            Self::Round => "Round",
            Self::Heart => "Heart",
            Self::Arrow => "Arrow",
            Self::Sword => "Sword",
            Self::Vase => "Vase",
            Self::Cup => "Cup",
            Self::Tree => "Tree",
            Self::Mushroom => "Shroom",
            Self::Pawn => "Pawn",
            Self::Ring => "Ring",
        }
    }

    /// The same corners, this many times as far apart.
    pub(crate) fn larger(self, times: f32) -> Vec<Corner> {
        let mut corners = self.outline();
        for corner in &mut corners {
            corner.at = corner.at.map(|v| v * times);
        }
        corners
    }

    /// Its corners, with its underside at 0.
    pub fn outline(self) -> Vec<Corner> {
        let corners = |all: &[[f32; 3]]| {
            let all = all.iter().map(|[x, y, round]| Corner {
                at: [*x, *y],
                round: *round,
            });
            all.collect()
        };
        // The same on the left, going down.
        let both = |half: &[[f32; 3]]| {
            let left = half.iter().rev().filter(|at| at[0] > 0.0);
            let left = left.map(|[x, y, round]| [-x, *y, *round]);
            corners(&half.iter().copied().chain(left).collect::<Vec<_>>())
        };
        match self {
            Self::Star => {
                let points = (0..10_u8).map(|point| {
                    let turn = f32::from(point) * std::f32::consts::PI / 5.0;
                    let far = if point % 2 == 0 { 0.5 } else { 0.21 };
                    // Its two feet are on the ground.
                    let low = 0.5 * (std::f32::consts::PI / 5.0).cos();
                    let at = [turn.sin() * far, turn.cos() * far + low];
                    Corner::sharp(at.map(|v| (v * 1000.0).round() / 1000.0))
                });
                points.collect()
            }
            Self::Square => square([0.0, 0.5], 0.5, 0.0),
            Self::Round => square([0.0, 0.5], 0.5, 1.0),
            Self::Heart => both(&[
                [0.0, 0.0, 0.0],
                [0.6, 0.5, 0.9],
                [0.5, 0.95, 1.0],
                [0.15, 0.95, 1.0],
                [0.0, 0.7, 0.0],
            ]),
            Self::Arrow => both(&[
                [0.15, 0.0, 0.0],
                [0.15, 0.55, 0.0],
                [0.4, 0.55, 0.0],
                [0.0, 1.0, 0.0],
            ]),
            Self::Sword => both(&[
                [0.05, 0.0, 0.5],
                [0.04, 0.25, 0.0],
                [0.2, 0.25, 0.5],
                [0.2, 0.32, 0.5],
                [0.07, 0.32, 0.0],
                [0.06, 1.05, 0.0],
                [0.0, 1.2, 0.0],
            ]),
            Self::Vase => corners(&[
                [0.0, 0.0, 0.0],
                [0.2, 0.0, 0.0],
                [0.45, 0.45, 1.0],
                [0.1, 0.8, 1.0],
                [0.25, 1.0, 0.0],
                [0.19, 1.0, 0.0],
                [0.05, 0.8, 1.0],
                [0.38, 0.45, 1.0],
                [0.15, 0.08, 0.0],
                [0.0, 0.08, 0.0],
            ]),
            Self::Cup => corners(&[
                [0.0, 0.0, 0.0],
                [0.28, 0.0, 0.3],
                [0.36, 0.7, 0.0],
                [0.31, 0.7, 0.0],
                [0.24, 0.08, 0.3],
                [0.0, 0.08, 0.0],
            ]),
            Self::Tree => corners(&[
                [0.0, 0.0, 0.0],
                [0.14, 0.0, 0.0],
                [0.12, 0.6, 0.0],
                [0.8, 0.6, 0.2],
                [0.35, 1.3, 0.0],
                [0.6, 1.3, 0.2],
                [0.0, 2.4, 0.0],
            ]),
            Self::Mushroom => corners(&[
                [0.0, 0.0, 0.0],
                [0.2, 0.0, 0.3],
                [0.12, 0.45, 0.0],
                [0.5, 0.4, 0.4],
                [0.45, 0.85, 1.0],
                [0.0, 0.9, 0.0],
            ]),
            Self::Pawn => corners(&[
                [0.0, 0.0, 0.0],
                [0.35, 0.0, 0.2],
                [0.35, 0.12, 0.2],
                [0.12, 0.25, 0.8],
                [0.09, 0.65, 0.0],
                [0.2, 0.68, 0.5],
                [0.12, 0.74, 0.0],
                [0.27, 0.85, 1.0],
                [0.2, 1.1, 1.0],
                [0.0, 1.1, 0.0],
            ]),
            Self::Ring => square([0.45, 0.15], 0.15, 1.0),
        }
    }
}

/// Four corners, `half` from `middle`.
pub(crate) fn square([x, y]: [f32; 2], half: f32, round: f32) -> Vec<Corner> {
    let ends = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    let corner = |[right, up]: [f32; 2]| Corner {
        at: [x + right * half, y + up * half],
        round,
    };
    ends.map(corner).into()
}

/// A small picture of one, with both halves when it is to be spun.
pub(crate) fn draw(world: &World, canvas: &mut Canvas, size: [f32; 2], stencil: Stencil) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let spun = SPUN.contains(&stencil);
    let line = super::board::bent(&stencil.outline());
    let reach = |way: usize| {
        let all = line.iter().map(|at| at[way]);
        let (low, high) = (
            all.clone().fold(f32::INFINITY, f32::min),
            all.fold(f32::NEG_INFINITY, f32::max),
        );
        [if spun && way == 0 { -high } else { low }, high]
    };
    let [wide, tall] = [reach(0), reach(1)];
    let room = [size[0] - 16.0, size[1] - 14.0];
    let times = (room[0] / (wide[1] - wide[0])).min(room[1] / (tall[1] - tall[0]));
    let color = theme.color(Token::Text);
    for side in [1.0, -1.0].into_iter().take(if spun { 2 } else { 1 }) {
        let points: Vec<[f32; 2]> = line
            .iter()
            .map(|at| {
                [
                    size[0] * 0.5 + (at[0] * side - (wide[0] + wide[1]) * 0.5) * times,
                    size[1] * 0.5 - (at[1] - (tall[0] + tall[1]) * 0.5) * times,
                ]
            })
            .collect();
        canvas.fill(Path::polygon(&points), color, FillRule::NonZero);
    }
}

#[cfg(test)]
mod tests {
    use rndr_motion::{Form, Sketch};

    use super::*;

    #[test]
    fn something_can_be_made_of_each_with_any_thickness_and_softness() {
        for make in [Make::Standing, Make::Lying, Make::Spun] {
            for stencil in FLAT.into_iter().chain(SPUN) {
                for (thick, soft) in [(0.05, 1.0), (0.3, 0.0), (3.0, 0.7)] {
                    let sketch = Sketch {
                        outline: stencil.outline(),
                        holes: Vec::new(),
                        make,
                        thick,
                        soft,
                    };
                    let form = Form::new(sketch);
                    let form = form.unwrap_or_else(|e| panic!("{stencil:?} {make:?}: {e}"));
                    let low = form.middle().y - form.size().y * 0.5;
                    assert!(make == Make::Lying || low.abs() < 0.1, "{stencil:?} {low}");
                }
            }
        }
    }
}
