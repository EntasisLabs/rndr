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
impl Component for Emissive {}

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

/// Light a node gives off onto nearby glass: its rims pick up the colour,
/// strongest on the side facing the node. A [`crate::fx::Glow`] emits too,
/// in its own colour. Paint only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emissive {
    /// Light colour. Alpha is ignored.
    pub color: Color,
    /// Strength, `0..=2`.
    pub intensity: f32,
    /// Reach in logical points beyond the node's edge (4–400).
    pub radius: f32,
}
impl Emissive {
    /// Full-strength light reaching 120 points.
    pub fn new(color: Color) -> Self {
        Self {
            color,
            intensity: 1.0,
            radius: 120.0, // design-lint: Light reach in points, not a UI corner.
        }
    }
    /// Same light at `amount` strength.
    pub fn intensity(mut self, amount: f32) -> Self {
        self.intensity = amount;
        self
    }
    /// Same light reaching `points` beyond the node.
    pub fn radius(mut self, points: f32) -> Self {
        self.radius = points;
        self
    }
}

/// One point light, in logical points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    /// Centre.
    pub center: [f32; 2],
    /// Distance at which the light has fallen to about a fifth.
    pub radius: f32,
    /// Colour.
    pub color: Color,
    /// Strength, `0..=2`.
    pub intensity: f32,
}

/// Most point lights a frame lights glass with; the strongest are kept.
pub const MAX_EMITTERS: usize = 8;

/// This frame's point lights from [`Emissive`] and glowing nodes, strongest
/// first, at most [`MAX_EMITTERS`]. Refreshed after layout each update.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Emitters(pub Vec<PointLight>);

fn finite(v: f32, low: f32, high: f32) -> f32 {
    if v.is_finite() {
        v.clamp(low, high)
    } else {
        low
    }
}

/// Gather the frame's emitters into [`Emitters`].
pub(crate) fn collect(world: &mut World) {
    let mut lights = Vec::new();
    let mut add = |world: &World, e: crate::Entity, color: Color, intensity: f32, reach: f32| {
        let Some(r) = world.get::<crate::Rect>(e).copied() else {
            return;
        };
        if !crate::slot::shown(world, e) || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let intensity = finite(intensity, 0.0, 2.0);
        if intensity <= 0.0 {
            return;
        }
        lights.push(PointLight {
            center: [r.x + r.w * 0.5, r.y + r.h * 0.5],
            radius: r.w.max(r.h) * 0.5 + finite(reach, 4.0, 400.0),
            color,
            intensity,
        });
    };
    for e in world.entities_with::<Emissive>() {
        let em = *world.get::<Emissive>(e).unwrap();
        add(world, e, em.color, em.intensity, em.radius);
    }
    for e in world.entities_with::<crate::fx::Glow>() {
        if world.has::<Emissive>(e) {
            continue;
        }
        let g = *world.get::<crate::fx::Glow>(e).unwrap();
        add(world, e, g.color, g.intensity, g.radius * 3.0);
    }
    lights.sort_by(|a, b| {
        (b.intensity * b.radius)
            .partial_cmp(&(a.intensity * a.radius))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    lights.truncate(MAX_EMITTERS);
    match world.resource_mut::<Emitters>() {
        Some(e) => e.0 = lights,
        None => {
            if !lights.is_empty() {
                world.insert_resource(Emitters(lights));
            }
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
            // design-lint: Key shadow alpha computed from height and exposure.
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
        color: Color::rgba(0.0, 0.0, 0.0, (0.3 * (1.0 - h / 24.0)).max(0.0) * exposure), // design-lint: Contact shadow alpha computed from height and exposure.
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

    #[test]
    fn emitters_keep_the_strongest_eight_shown_lights() {
        let mut w = World::new();
        let rect = |x: f32| crate::Rect {
            x,
            y: 0.0,
            w: 20.0,
            h: 20.0,
        };
        for i in 0..12 {
            let e = w.spawn((rect(i as f32 * 30.0),));
            w.insert(
                e,
                Emissive::new(Color::rgb(1.0, 0.0, 0.0)).intensity(0.1 * (i + 1) as f32),
            );
        }
        let off = w.spawn((rect(500.0), crate::Hidden));
        w.insert(off, Emissive::new(Color::rgb(0.0, 1.0, 0.0)).intensity(2.0));
        // A strong, wide glow ranks among them.
        w.spawn((
            rect(600.0),
            crate::fx::Glow::new(Color::rgb(0.0, 0.0, 1.0))
                .intensity(1.0)
                .radius(96.0),
        ));
        collect(&mut w);
        let lights = &w.resource::<Emitters>().unwrap().0;
        assert_eq!(lights.len(), MAX_EMITTERS);
        assert!(
            lights.iter().all(|l| l.color.g == 0.0),
            "hidden emitter left out"
        );
        assert!(
            lights
                .windows(2)
                .all(|p| p[0].intensity * p[0].radius >= p[1].intensity * p[1].radius),
            "strongest first"
        );
        assert!(lights.iter().any(|l| l.color.b == 1.0), "glows emit");
    }
}
