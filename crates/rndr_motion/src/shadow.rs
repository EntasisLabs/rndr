//! Where the light looks from, to find what it can't reach.

use glam::{Mat4, Vec3, Vec4};

use crate::scene::{Scene3d, Shape};

/// The scene seen from the light, for a square shadow map.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ShadowView {
    /// From the world to the map. Depth runs from 0 nearest the light to 1.
    pub matrix: Mat4,
    /// The size of one texel in the world.
    pub texel: f32,
    /// Texels along each side of the map.
    pub resolution: u32,
    /// Texels between the samples that soften an edge.
    pub apart: f32,
    /// The square of how much further the map's depth reaches than half its
    /// width. It turns a surface's tilt into a slope across the map.
    pub slope: f32,
}

/// The smallest map worth drawing.
const LEAST: u32 = 64;

impl Scene3d {
    /// Fitted around the shapes, since nothing outside them can cast. `None`
    /// when nothing does. The map has at most `most` texels to a side.
    pub(crate) fn shadow_view(&self, most: u32) -> Option<ShadowView> {
        let toward = self.light.toward.try_normalize()?;
        if self.light.intensity <= 0.0 {
            return None;
        }
        let across = toward.any_orthonormal_vector();
        let to_light = Mat4::from_cols(
            across.extend(0.0),
            toward.cross(across).extend(0.0),
            toward.extend(0.0),
            Vec4::W,
        )
        .transpose();
        let mut low = Vec3::INFINITY;
        let mut high = Vec3::NEG_INFINITY;
        for cube in self.cubes.iter().filter(|c| c.shape != Shape::Bone) {
            let model = to_light * cube.model();
            for corner in 0..8 {
                let side = |bit: u32| if corner >> bit & 1 == 1 { 0.5 } else { -0.5 };
                let thick = f32::from(u8::from(cube.shape != Shape::Plane));
                let at = model.transform_point3(Vec3::new(side(0), side(1) * thick, side(2)));
                low = low.min(at);
                high = high.max(at);
            }
        }
        for skin in &self.skins {
            let boxes = skin.boxes(&self.cubes).unwrap_or_default();
            for at in skin.model.corners(&boxes, &skin.morphs) {
                let at = to_light.transform_point3(at);
                low = low.min(at);
                high = high.max(at);
            }
        }
        let size = high - low;
        if !size.is_finite() {
            return None;
        }
        // Growing in steps and moving by whole texels keeps the edges of still
        // shadows from crawling while something else moves.
        let needed = size.x.max(size.y).max(0.1) * 1.05;
        let side = ((needed.log2() * 4.0).ceil() / 4.0).exp2();
        // Five samples across span the blur. Farther apart than two texels they
        // would show as bands, so a soft shadow uses a coarser map instead.
        let wanted = (side * 4.0 / self.light.softness.max(1e-4)).log2().floor();
        let resolution = (wanted.min(16.0).exp2() as u32).clamp(LEAST.min(most), most);
        let texel = side / resolution as f32;
        let apart = (self.light.softness / 2.0 / texel).clamp(1.0, 2.0);
        let centre = ((low + high) * 0.5 / texel).round() * texel;
        let margin = size.z * 0.01 + 0.01;
        let depth = size.z + margin * 2.0;
        let fit = Mat4::from_translation(Vec3::new(0.0, 0.0, (high.z + margin) / depth))
            * Mat4::from_scale(Vec3::new(2.0 / side, 2.0 / side, -1.0 / depth))
            * Mat4::from_translation(Vec3::new(-centre.x, -centre.y, 0.0));
        Some(ShadowView {
            matrix: fit * to_light,
            texel,
            resolution,
            apart,
            slope: (side / (2.0 * depth)).powi(2),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cube;
    use glam::Quat;

    #[test]
    fn the_shadow_view_holds_every_cube_nearest_the_light_first() {
        let cube = |position, scale| Cube {
            position,
            scale,
            rotation: Quat::from_rotation_y(0.7),
            ..Cube::default()
        };
        let mut scene = Scene3d {
            cubes: vec![
                cube(Vec3::new(-3.0, 0.5, 1.0), Vec3::ONE),
                cube(Vec3::new(4.0, 2.0, -2.0), Vec3::new(1.0, 3.0, 0.2)),
            ],
            ..Scene3d::default()
        };
        for toward in [
            Vec3::Y,
            Vec3::new(0.45, 0.8, 0.9),
            Vec3::new(-5.0, 0.1, 0.0),
        ] {
            scene.light.toward = toward;
            let view = scene.shadow_view(1024).unwrap();
            for cube in &scene.cubes {
                for corner in [
                    Vec3::splat(-0.5),
                    Vec3::splat(0.5),
                    Vec3::new(0.5, -0.5, 0.5),
                ] {
                    let world = cube.model().transform_point3(corner);
                    let at = view.matrix.project_point3(world);
                    assert!(at.x.abs() < 1.0 && at.y.abs() < 1.0, "{at}");
                    assert!(at.z > 0.0 && at.z < 1.0, "{at}");
                    let nearer = view.matrix.project_point3(world + toward * 0.01);
                    assert!(nearer.z < at.z);
                }
            }
        }
        scene.light.softness = 0.0;
        assert_eq!(scene.shadow_view(1024).unwrap().resolution, 1024);
        scene.light.softness = 0.2;
        let soft = scene.shadow_view(1024).unwrap();
        let blur = soft.apart * soft.texel * 2.0;
        assert!((blur - 0.2).abs() < 1e-3, "{blur}");
        scene.light.intensity = 0.0;
        assert!(scene.shadow_view(1024).is_none());
        scene.light.intensity = 1.0;
        scene.cubes.clear();
        assert!(scene.shadow_view(1024).is_none());
    }
}
