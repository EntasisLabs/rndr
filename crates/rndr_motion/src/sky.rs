//! What `Frame` in viewport.wgsl says about the sky, and the instances of sparks.

use glam::{Vec3, Vec4};
use rndr_core::Color;

use crate::document::{Sky, SkyKind};
use crate::scene::{Scene3d, Speck};
use crate::viewport::linear;

/// Nine vectors.
pub(crate) const FLOATS: usize = 36;
/// A place with a size, a colour, and a look.
pub(crate) const SPARK_FLOATS: usize = 12;

/// What is in each sky, besides its colours.
struct Heavens {
    stars: f32,
    clouds: f32,
    /// How bright the sun's disc is, and how much light is around it.
    disc: f32,
    halo: f32,
    /// How large it is: degrees from its middle to its edge.
    wide: f32,
    /// How soon its colour changes above the horizon.
    soon: f32,
}

impl Heavens {
    fn of(kind: SkyKind) -> Self {
        let (stars, clouds, disc, halo, wide, soon) = match kind {
            SkyKind::Day => (0.0, 0.85, 5.0, 0.8, 2.0, 4.0),
            SkyKind::Sunset => (0.0, 0.7, 4.0, 1.7, 3.4, 7.0),
            SkyKind::Night => (1.0, 0.0, 1.5, 0.5, 2.4, 6.0),
            SkyKind::Space => (1.2, 0.0, 5.0, 0.25, 1.6, 2.0),
        };
        Self {
            stars,
            clouds,
            disc,
            halo,
            wide,
            soon,
        }
    }
}

/// White light tinted by `color`, about as bright.
fn tint(color: Vec3, share: f32) -> Vec3 {
    let bright = color.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    // Pure blue is dark, and would end up much too strong.
    let whole = bright.max(color.max_element() / 1.7).max(1e-4);
    Vec3::ONE.lerp(color / whole, share)
}

fn rgb(color: Color) -> Vec3 {
    linear(color).truncate()
}

impl Scene3d {
    /// From `right` to the end of `Frame`.
    pub(crate) fn air(&self, aspect: f32) -> [f32; FLOATS] {
        let camera = self.camera;
        let ahead = (camera.target - camera.eye()).normalize_or(Vec3::NEG_Z);
        let right = ahead.cross(Vec3::Y).normalize_or(Vec3::X);
        let half = camera.half_height(aspect);
        let up = right.cross(ahead) * half;
        let right = right * half * aspect;
        let rows = match &self.sky {
            None => [
                right.extend(0.0),
                up.extend(0.0),
                ahead.extend(0.0),
                Vec4::ZERO,
                Vec4::ZERO,
                Vec4::ZERO,
                Vec4::W,
                Vec4::new(1.0, 1.0, 1.0, 0.0),
                Vec4::new(0.6, 0.6, 0.6, 0.0),
            ],
            Some(sky) => {
                let has = Heavens::of(sky.kind);
                let Sky { fog, .. } = *sky;
                let (top, horizon, ground) = (rgb(sky.top), rgb(sky.horizon), rgb(sky.ground));
                let light = rgb(self.light.color);
                let sun = light / light.max_element().max(1e-4);
                let sun = sun * (self.light.intensity / 0.3).min(1.0);
                let above = tint(horizon.lerp(top, 0.65), 0.4);
                let below = tint(ground, 0.4) * 0.6;
                [
                    right.extend(has.disc),
                    up.extend(has.halo),
                    ahead.extend(fog * 0.045),
                    top.extend(has.stars),
                    horizon.extend(has.clouds),
                    ground.extend(f32::from(u8::from(sky.has_ground()))),
                    sun.extend(has.wide.to_radians().cos()),
                    above.extend(1.0),
                    below.extend(has.soon),
                ]
            }
        };
        let mut floats = [0.0; FLOATS];
        for (into, row) in floats.as_chunks_mut::<4>().0.iter_mut().zip(rows) {
            *into = row.to_array();
        }
        floats
    }

    /// `SparkIn` for each spark, the farthest first.
    pub(crate) fn spark_instances(&self) -> Vec<f32> {
        let eye = self.camera.eye();
        let mut sparks: Vec<_> = self.sparks.iter().collect();
        let far = |at: Vec3| at.distance_squared(eye);
        sparks.sort_by(|a, b| far(b.at).total_cmp(&far(a.at)));
        let instance = |spark: &crate::Spark| {
            let speck = match spark.speck {
                Speck::Soft => 0.0,
                Speck::Star => 1.0,
                Speck::Flake => 2.0,
            };
            let look = [spark.glow, speck, spark.turn, 0.0];
            let at = spark.at.extend(spark.size).to_array();
            [at, linear(spark.color).to_array(), look]
        };
        sparks.into_iter().flat_map(instance).flatten().collect()
    }

    /// Whether anything in it can be brighter than white.
    pub(crate) fn is_bright(&self) -> bool {
        self.sky.is_some()
            || self.cubes.iter().any(|cube| cube.look.glow > 0.0)
            || self.sparks.iter().any(|spark| spark.glow > 0.0)
            || self.lights.iter().any(|l| l.intensity > 0.0)
            || self
                .fog
                .is_some_and(|f| f.density > 0.0 && (f.inscattering > 0.0 || f.shafts > 0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Fog, LocalLight};

    #[test]
    fn is_bright_activates_for_local_lights_and_sun_scattered_fog() {
        let mut scene = Scene3d::default();
        assert!(!scene.is_bright());

        scene.lights.push(LocalLight::point(
            Vec3::new(0.0, 2.0, 2.0),
            Color::WHITE,
            10.0,
            10.0,
        ));
        assert!(scene.is_bright());

        scene.lights.clear();
        assert!(!scene.is_bright());

        scene.fog = Some(Fog::default());
        assert!(scene.is_bright());
    }
}
