//! The colours beside the pen.

use rndr_core::{Color, World};
use rndr_paint::{Canvas, FillRule, Stroke};
use rndr_ui::{Token, UiTheme};

use crate::sun::circle;

const ACROSS: usize = 7;
const CELL: f32 = 34.0;
const RADIUS: f32 = 11.0;

/// The height it needs for `count` colours.
pub const fn height(count: usize) -> f32 {
    CELL * count.div_ceil(ACROSS) as f32
}

/// The colour under `at`, counted from the first.
pub fn at([x, y]: [f32; 2], count: usize) -> Option<usize> {
    let [column, row] = [x, y].map(|v| (v / CELL).floor());
    let inside = (0.0..ACROSS as f32).contains(&column) && row >= 0.0;
    let index = inside.then_some(row as usize * ACROSS + column as usize)?;
    (index < count).then_some(index)
}

fn middle(index: usize) -> [f32; 2] {
    [index % ACROSS, index / ACROSS].map(|i| (i as f32 + 0.5) * CELL)
}

pub fn draw(world: &World, canvas: &mut Canvas, colors: &[Color], picked: Color) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    for (index, color) in colors.iter().enumerate() {
        let dot = circle(middle(index), RADIUS);
        canvas.fill(dot.clone(), *color, FillRule::NonZero);
        // Dark colours would be lost on the panel without an edge.
        let edge = theme.color(Token::StrongStroke);
        canvas.stroke(dot, edge, Stroke::solid(1.0));
        if *color == picked {
            let ring = circle(middle(index), RADIUS + 3.5);
            canvas.stroke(ring, theme.color(Token::Focus), Stroke::solid(2.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_on_a_colour_finds_it() {
        for index in 0..10 {
            assert_eq!(at(middle(index), 10), Some(index));
        }
        for outside in [middle(10), [-1.0, 5.0], [CELL * 7.0 + 1.0, 5.0]] {
            assert_eq!(at(outside, 10), None);
        }
        assert_eq!(height(14), CELL * 2.0);
    }
}
