//! Scene light: one key light ([`crate::LightEnvironment`]) and a height per
//! node ([`Elevation`]), so depth reads the same way across a screen.
//!
//! A node with an [`Elevation`] casts two shadows away from the light: a soft
//! key shadow that lengthens, softens and fades as the node rises, and a tight
//! contact shadow under its edge that fades as it lifts off. Glass with an
//! `Elevation` uses it as its height, so its own cast shadow agrees. Animate
//! height with [`crate::motion::Prop::Elevation`]; move the light by setting
//! the `LightEnvironment` resource. Authored [`crate::Shadows`] still draw as
//! before, under these.
//!
//! Without an `Elevation` nothing changes. Paint only: layout and hit testing
//! are unaffected.
use crate::world::{Component, World};
use crate::{Color, LightEnvironment, Shadow};

impl Component for Elevation {}

/// Height above the surface below, in logical points (0–64).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Elevation(pub f32);

impl Elevation {
    /// The height, bounded to 0–64 points; not finite is 0.
    pub fn points(self) -> f32 {
        if self.0.is_finite() {
            self.0.clamp(0.0, 64.0)
        } else {
            0.0
        }
    }
}

/// The scene light: the world's [`LightEnvironment`], or the default glass
/// studio light.
pub fn scene_light(world: &World) -> LightEnvironment {
    world
        .resource::<LightEnvironment>()
        .copied()
        .unwrap_or_else(|| crate::optical_material::OpticalMaterial::default().light)
}

/// Where a shadow lands for a node `height` points up, in points: away from
/// the light and at most `height` long, the same as glass's cast shadow.
pub fn shadow_offset(height: f32, light: LightEnvironment) -> [f32; 2] {
    let [x, y, z] = light.direction;
    let n = (x * x + y * y + z * z).sqrt();
    if !(n.is_finite() && n > 1e-6) || height <= 0.0 {
        return [0.0, 0.0];
    }
    let (x, y, z) = (x / n, y / n, z / n);
    let k = height * 0.5 / (-z).max(0.35);
    let o = [-x * k, -y * k];
    let len = (o[0] * o[0] + o[1] * o[1]).sqrt();
    if len > height {
        [o[0] * height / len, o[1] * height / len]
    } else {
        o
    }
}

/// The key and contact shadows a node `height` points up casts, painted in
/// that order. Empty below a quarter point.
pub fn cast_shadows(height: f32, light: LightEnvironment) -> Vec<Shadow> {
    let h = Elevation(height).points();
    if h < 0.25 {
        return Vec::new();
    }
    let exposure = if light.exposure.is_finite() {
        light.exposure.clamp(0.0, 2.0)
    } else {
        1.0
    };
    let offset = shadow_offset(h, light);
    // Key: longer, softer and fainter the higher it is.
    let key = Shadow {
        offset,
        blur: 2.0 + h * 0.9,
        spread: 0.0,
        color: Color::rgba(
            0.0,
            0.0,
            0.0,
            (0.42 - h * 0.004).clamp(0.18, 0.42) * exposure,
        ),
        inset: false,
    };
    // Contact: tight under the edge, gone once the node is well off the surface.
    let contact = Shadow {
        offset: [offset[0] * 0.15, offset[1] * 0.15],
        blur: 1.5 + h * 0.12,
        spread: -0.5,
        color: Color::rgba(0.0, 0.0, 0.0, (0.3 * (1.0 - h / 24.0)).max(0.0) * exposure),
        inset: false,
    };
    [key, contact]
        .into_iter()
        .filter(|s| s.color.a > 0.004)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(direction: [f32; 3]) -> LightEnvironment {
        LightEnvironment {
            direction,
            exposure: 1.0,
        }
    }

    #[test]
    fn shadows_fall_away_from_the_light_and_follow_it() {
        let top_left = light([-0.4, -0.6, -1.0]);
        let o = shadow_offset(12.0, top_left);
        assert!(o[0] > 0.0 && o[1] > 0.0, "down and right: {o:?}");
        let o2 = shadow_offset(12.0, light([0.4, -0.6, -1.0]));
        assert!(o2[0] < 0.0 && o2[1] > 0.0, "light moved right, shadow left");
        // Grazing light is bounded to the height.
        let grazing = shadow_offset(10.0, light([-1.0, 0.0, -0.01]));
        assert!((grazing[0].hypot(grazing[1]) - 10.0).abs() < 1e-3);
        assert_eq!(shadow_offset(0.0, top_left), [0.0, 0.0]);
    }

    #[test]
    fn higher_means_longer_softer_fainter_and_less_contact() {
        let l = light([-0.4, -0.6, -1.0]);
        let low = cast_shadows(4.0, l);
        let high = cast_shadows(32.0, l);
        assert_eq!(low.len(), 2, "key and contact");
        assert_eq!(high.len(), 1, "contact gone when lifted");
        assert!(high[0].offset[1] > low[0].offset[1]);
        assert!(high[0].blur > low[0].blur);
        assert!(high[0].color.a < low[0].color.a);
        assert!(cast_shadows(0.0, l).is_empty());
        assert!(cast_shadows(f32::NAN, l).is_empty());
    }
}
