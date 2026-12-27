//! The pad that aims the light: the sky from above, turned as the view is.
//!
//! The middle is overhead and the rim is the horizon. The light on the left of
//! the pad lights the scene from the left of the viewport.

use rndr_core::{Color, World};
use rndr_paint::{Canvas, FillRule, Path, Stroke};
use rndr_ui::{Token, UiTheme};

/// The height it needs.
pub const HEIGHT: f32 = 150.0;
const EDGE: f32 = 10.0;
/// A light on the horizon throws shadows that never end.
const LOWEST: f32 = 3.0;

fn rim([width, height]: [f32; 2]) -> ([f32; 2], f32) {
    let radius = (width.min(height) / 2.0 - EDGE).max(1.0);
    ([width / 2.0, height / 2.0], radius)
}

/// The light's angles in degrees with the pointer at `at`. `yaw` is the
/// camera's, in radians.
pub fn aim(at: [f32; 2], size: [f32; 2], yaw: f32) -> [f32; 2] {
    let (centre, radius) = rim(size);
    let (x, y) = (at[0] - centre[0], at[1] - centre[1]);
    let up = 90.0 * (1.0 - x.hypot(y) / radius);
    let around = x.atan2(y).to_degrees() + yaw.to_degrees();
    [(around + 180.0).rem_euclid(360.0) - 180.0, up.max(LOWEST)]
}

/// Where the light shows. Below the horizon it stays on the rim.
fn place([around, up]: [f32; 2], size: [f32; 2], yaw: f32) -> [f32; 2] {
    let (centre, radius) = rim(size);
    let (sin, cos) = (around.to_radians() - yaw).sin_cos();
    let out = radius * (1.0 - up / 90.0).clamp(0.0, 1.0);
    [centre[0] + sin * out, centre[1] + cos * out]
}

pub fn circle(centre: [f32; 2], radius: f32) -> Path {
    Path::ellipse(centre, [radius; 2])
}

/// Draws the pad for a light of `color`.
pub fn draw(
    world: &World,
    canvas: &mut Canvas,
    size: [f32; 2],
    angles: [f32; 2],
    color: Color,
    yaw: f32,
) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let (centre, radius) = rim(size);
    let disc = circle(centre, radius);
    canvas.fill(disc.clone(), theme.color(Token::Canvas), FillRule::NonZero);
    let thin = Stroke::solid(1.0);
    canvas.stroke(disc, theme.color(Token::StrongStroke), thin.clone());
    let half = circle(centre, radius / 2.0);
    canvas.stroke(half, theme.color(Token::SubtleStroke), thin);

    let at = place(angles, size, yaw);
    let beam = Stroke::solid(1.5);
    canvas.stroke(Path::line(at, centre), theme.color(Token::Secondary), beam);
    let dot = circle(centre, 2.5);
    canvas.fill(dot, theme.color(Token::Secondary), FillRule::NonZero);
    let sun = circle(at, 7.0);
    if angles[1] >= 0.0 {
        canvas.fill(sun.clone(), color, FillRule::NonZero);
    }
    canvas.stroke(sun, theme.color(Token::Accent), Stroke::solid(2.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_goes_where_the_pointer_is() {
        let size = [240.0, HEIGHT];
        for yaw in [0.0, 0.6, -2.5] {
            for at in [[120.0, 40.0], [90.0, 80.0], [150.0, 100.0]] {
                let shown = place(aim(at, size, yaw), size, yaw);
                assert!((shown[0] - at[0]).abs() < 0.01, "{shown:?} {at:?}");
                assert!((shown[1] - at[1]).abs() < 0.01, "{shown:?} {at:?}");
            }
        }
        // Low on the pad is the viewer's side, which starts as +Z.
        assert_eq!(aim([120.0, 100.0], size, 0.0)[0], 0.0);
        assert!((aim([160.0, 75.0], size, 0.0)[0] - 90.0).abs() < 0.01);
        assert_eq!(aim([239.0, 75.0], size, 0.0)[1], LOWEST);
    }
}
