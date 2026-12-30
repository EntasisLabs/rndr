//! Where the light looks from, to find what it can't reach.

use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::scene::{Floor, Scene3d, Shape, ViewMode};

/// Number of directional shadow cascades.
pub(crate) const CASCADE_COUNT: usize = 4;

/// Total `f32` count packed by [`CascadeSet::uniform_floats`] for WGSL `CsmData`:
/// - `0..64`:  `matrices: array<mat4x4<f32>, 4>` (256 bytes)
/// - `64..68`: `splits: vec4<f32>` (16 bytes)
/// - `68..84`: `params: array<vec4<f32>, 4>` (64 bytes, each `[enabled, apart_uv, texel_world, slope]`)
///
/// Total = 84 floats = 336 bytes (16-byte aligned).
pub(crate) const CSM_UNIFORM_FLOATS: usize = CASCADE_COUNT * 16 + 4 + CASCADE_COUNT * 4;

/// Practical split blend factor (GPU Gems 3 / UE5): `lerp(linear, log, CASCADE_LAMBDA)`.
const CASCADE_LAMBDA: f32 = 0.65;
/// Fractional depth overlap into the previous cascade's 10% transition band.
const CASCADE_OVERLAP: f32 = 0.1;
/// Minimum far range for cascade distribution in scene units.
const MIN_CASCADE_RANGE: f32 = 6.0;

/// The scene seen from the light, for a square shadow map.
#[cfg(test)]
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

/// A single stabilized orthographic slice of a directional cascaded shadow map.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cascade {
    /// World to light clip space (`x, y in [-1, 1]`, `z in [0, 1]`, 0 nearest the light).
    pub matrix: Mat4,
    /// World-space size of one shadow map texel.
    pub texel: f32,
    /// Normal slope conversion factor, matching [`ShadowView::slope`].
    pub slope: f32,
    /// PCF sample offset in shadow map UV space (`texel_step / resolution`).
    pub apart: f32,
    /// Positive view-space far depth of this cascade slice.
    pub split_depth: f32,
}

/// Four-cascade stabilized directional shadow map set ready for GPU upload.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CascadeSet {
    /// Ordered near-to-far cascades.
    pub cascades: [Cascade; CASCADE_COUNT],
    /// Per-cascade square resolution in texels, clamped to `most`.
    pub resolution: u32,
    /// Number of active cascades (`1..=CASCADE_COUNT`).
    pub active: usize,
}

impl CascadeSet {
    /// Packs `CsmData` into 84 `f32` values (336 bytes, 16-byte aligned) matching
    /// `struct CsmData` in `csm.wgsl` byte-for-byte:
    /// - `0..64`:  4 × `mat4x4<f32>` (column-major)
    /// - `64..68`: `splits: vec4<f32>` (positive view-space far depth per cascade)
    /// - `68..84`: `params: array<vec4<f32>, 4>` (`[enabled, apart_uv, texel_world, slope]`)
    pub fn uniform_floats(&self) -> [f32; CSM_UNIFORM_FLOATS] {
        let mut out = [0.0_f32; CSM_UNIFORM_FLOATS];
        for (i, cascade) in self.cascades.iter().enumerate() {
            let base = i * 16;
            out[base..base + 16].copy_from_slice(&cascade.matrix.to_cols_array());
            out[64 + i] = cascade.split_depth;
            let p = 68 + i * 4;
            let enabled = if i < self.active { 1.0 } else { 0.0 };
            out[p..p + 4].copy_from_slice(&[enabled, cascade.apart, cascade.texel, cascade.slope]);
        }
        out
    }

    /// Disabled `CsmData` uniform payload (identity matrices, zero splits and params).
    pub fn empty_uniform_floats() -> [f32; CSM_UNIFORM_FLOATS] {
        let mut out = [0.0_f32; CSM_UNIFORM_FLOATS];
        let id = Mat4::IDENTITY.to_cols_array();
        for i in 0..CASCADE_COUNT {
            let base = i * 16;
            out[base..base + 16].copy_from_slice(&id);
        }
        out
    }
}

/// The smallest map worth drawing.
const LEAST: u32 = 64;

/// Quantize a positive extent into `2^(1/4)` steps so small camera moves do not
/// perturb the shadow map texel size or split boundaries.
fn quantize_extent(value: f32) -> f32 {
    ((value.max(1e-4).log2() * 4.0).ceil() / 4.0).exp2()
}

/// Build the light-space orthonormal rotation matrix (`+Z` points toward the light).
fn light_basis(toward: Vec3) -> Mat4 {
    let across = toward.any_orthonormal_vector();
    Mat4::from_cols(
        across.extend(0.0),
        toward.cross(across).extend(0.0),
        toward.extend(0.0),
        Vec4::W,
    )
    .transpose()
}

impl Scene3d {
    /// Collect light-space caster AABB (`[low, high]`), maximum world-space
    /// distance from `reference` (including ground-projected shadows when a
    /// ground plane is active), and minimum light-space receiver Z.
    fn caster_bounds(
        &self,
        to_light: Mat4,
        toward: Vec3,
        reference: Option<Vec3>,
    ) -> Option<(Vec3, Vec3, f32, f32)> {
        let mut low = Vec3::INFINITY;
        let mut high = Vec3::NEG_INFINITY;
        let mut max_reach = 0.0_f32;
        let mut receiver_low_z = f32::INFINITY;
        let has_ground = self.floor != Floor::None || self.sky.is_some_and(|sky| sky.has_ground());
        let project_ground = has_ground && toward.y > 0.02;

        let mut include = |world: Vec3, at: Vec3| {
            low = low.min(at);
            high = high.max(at);
            receiver_low_z = receiver_low_z.min(at.z);
            if let Some(origin) = reference {
                max_reach = max_reach.max(world.distance(origin));
            }
            if project_ground && world.y > 0.0 {
                // Where this caster corner's shadow lands on y = 0 along `-toward`.
                let along = (world.y / toward.y).min(60.0);
                let ground_pt = world - toward * along;
                receiver_low_z = receiver_low_z.min(to_light.transform_point3(ground_pt).z);
                if let Some(origin) = reference {
                    max_reach = max_reach.max(ground_pt.distance(origin));
                }
            }
        };

        for cube in self.cubes.iter().filter(|c| c.shape != Shape::Bone) {
            let world_model = cube.model();
            let light_model = to_light * world_model;
            let thick = f32::from(u8::from(cube.shape != Shape::Plane));
            for corner in 0..8 {
                let side = |bit: u32| if corner >> bit & 1 == 1 { 0.5 } else { -0.5 };
                let local = Vec3::new(side(0), side(1) * thick, side(2));
                let world = world_model.transform_point3(local);
                let at = light_model.transform_point3(local);
                include(world, at);
            }
        }
        for skin in &self.skins {
            let boxes = skin.boxes(&self.cubes).unwrap_or_default();
            for world in skin.model.corners(&boxes, &skin.morphs) {
                let at = to_light.transform_point3(world);
                include(world, at);
            }
        }
        if let Some(terrain) = &self.terrain {
            let (t_min, t_max) = terrain.bounds();
            for corner in 0..8 {
                let x = if corner & 1 == 0 { t_min.x } else { t_max.x };
                let y = if corner & 2 == 0 { t_min.y } else { t_max.y };
                let z = if corner & 4 == 0 { t_min.z } else { t_max.z };
                let world = Vec3::new(x, y, z);
                let at = to_light.transform_point3(world);
                include(world, at);
            }
        }
        if !(high - low).is_finite() {
            return None;
        }
        Some((low, high, max_reach, receiver_low_z))
    }

    /// Fitted around the shapes, since nothing outside them can cast. `None`
    /// when nothing does. The map has at most `most` texels to a side.
    #[cfg(test)]
    pub(crate) fn shadow_view(&self, most: u32) -> Option<ShadowView> {
        let toward = self.light.toward.try_normalize()?;
        if self.light.intensity <= 0.0 {
            return None;
        }
        let to_light = light_basis(toward);
        let (low, high, _, _) = self.caster_bounds(to_light, toward, None)?;
        let size = high - low;
        // Growing in steps and moving by whole texels keeps the edges of still
        // shadows from crawling while something else moves.
        let needed = size.x.max(size.y).max(0.1) * 1.05;
        let side = quantize_extent(needed);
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

    /// Four stabilized shadow cascades fitted around the camera frustum slices
    /// and scene shadow casters. Returns `None` if the light is disabled or no
    /// shadow casters exist.
    pub(crate) fn shadow_cascades(&self, aspect: f32, most: u32) -> Option<CascadeSet> {
        let toward = self.light.toward.try_normalize()?;
        if self.light.intensity <= 0.0 || most == 0 {
            return None;
        }
        let aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            1.0
        };
        let to_light = light_basis(toward);
        let view = self.camera.view();
        let (caster_low, caster_high, caster_target_radius, receiver_low_z) =
            self.caster_bounds(to_light, toward, Some(self.camera.target))?;

        let (cam_near, cam_far) = self.camera.near_far();
        let near = cam_near.max(1e-3);
        let far = cam_far.max(near + 0.1);
        let min_range = MIN_CASCADE_RANGE.min(far);
        // Triangle-inequality upper bound from eye to farthest caster or ground-projected
        // shadow point: completely invariant to camera yaw/pitch orbiting, preventing
        // cascade split jumps and texel swimming during rotation.
        let caster_max_dist = self.camera.distance + caster_target_radius;
        let padded_dist = caster_max_dist * 1.02;
        let max_dist = if padded_dist <= min_range {
            min_range
        } else {
            quantize_extent(padded_dist).clamp(min_range, far)
        };

        // GPU Gems 3 / UE5 practical split scheme: lerp(linear, log, 0.65).
        let mut splits = [0.0_f32; CASCADE_COUNT];
        for (i, slot) in splits.iter_mut().enumerate() {
            let p = (i + 1) as f32 / CASCADE_COUNT as f32;
            let linear_split = near + (max_dist - near) * p;
            let log_split = near * (max_dist / near).powf(p);
            *slot = linear_split + (log_split - linear_split) * CASCADE_LAMBDA;
        }

        // Unproject the 4 near and 4 far frustum rays once from camera view/projection.
        let proj = self.camera.projection(aspect);
        let inv_vp = (proj * view).inverse();
        let ndc_xy = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];
        let near_corners = ndc_xy.map(|(x, y)| inv_vp.project_point3(Vec3::new(x, y, 0.0)));
        let far_corners = ndc_xy.map(|(x, y)| inv_vp.project_point3(Vec3::new(x, y, 1.0)));

        let caster_size = caster_high - caster_low;
        let caster_center = (caster_low + caster_high) * 0.5;
        let caster_side = caster_size.x.max(caster_size.y).max(0.1) * 1.05;
        let inv_depth_range = 1.0 / (far - near);

        struct Slice {
            frustum_center: Vec3,
            frustum_low_z: f32,
            frustum_high_z: f32,
            raw_side: f32,
            split_depth: f32,
        }

        let mut slices = Vec::with_capacity(CASCADE_COUNT);
        for i in 0..CASCADE_COUNT {
            let prev_split = if i == 0 { near } else { splits[i - 1] };
            let curr_split = splits[i];
            let slice_near = if i == 0 {
                near
            } else {
                let prev_base = if i == 1 { near } else { splits[i - 2] };
                let prev_span = (prev_split - prev_base).max(0.0);
                (prev_split - prev_span * CASCADE_OVERLAP).max(near)
            };
            let t_near = ((slice_near - near) * inv_depth_range).clamp(0.0, 1.0);
            let t_far = ((curr_split - near) * inv_depth_range).clamp(0.0, 1.0);

            let mut corners = [Vec3::ZERO; 8];
            let mut center_world = Vec3::ZERO;
            for r in 0..4 {
                let c_near = near_corners[r].lerp(far_corners[r], t_near);
                let c_far = near_corners[r].lerp(far_corners[r], t_far);
                corners[r] = c_near;
                corners[r + 4] = c_far;
                center_world += c_near + c_far;
            }
            center_world *= 0.125;

            let mut sphere_extent = 0.0_f32;
            let mut frustum_low_z = f32::INFINITY;
            let mut frustum_high_z = f32::NEG_INFINITY;
            for &corner in &corners {
                sphere_extent = sphere_extent.max(corner.distance(center_world));
                let lz = to_light.transform_point3(corner).z;
                frustum_low_z = frustum_low_z.min(lz);
                frustum_high_z = frustum_high_z.max(lz);
            }

            let frustum_center = to_light.transform_point3(center_world);
            let frustum_side = (sphere_extent * 2.0 * 1.02).max(0.1);
            slices.push(Slice {
                frustum_center,
                frustum_low_z,
                frustum_high_z,
                raw_side: frustum_side.min(caster_side),
                split_depth: curr_split,
            });
        }

        // If cascade 0 already covers the entire caster footprint in light XY, all
        // 4 cascades would render identical maps; collapse to a single cascade unless
        // the user is explicitly inspecting cascade splits.
        let single_cascade =
            self.view_mode != ViewMode::Cascades && slices[0].raw_side >= caster_side * 0.99;
        let active = if single_cascade { 1 } else { CASCADE_COUNT };
        if single_cascade {
            let full_low_z = slices
                .iter()
                .fold(f32::INFINITY, |acc, s| acc.min(s.frustum_low_z));
            let full_high_z = slices
                .iter()
                .fold(f32::NEG_INFINITY, |acc, s| acc.max(s.frustum_high_z));
            slices[0].frustum_low_z = full_low_z;
            slices[0].frustum_high_z = full_high_z;
            slices[0].split_depth = max_dist;
        }

        // Choose map resolution smoothly from `caster_side` and `light.softness`
        // (matching `shadow_view` with no threshold jump at 0.05) so every cascade
        // keeps crisp texels while its 5x5 PCF kernel covers `softness`, unless an
        // explicit opt-in `shadow_map_resolution` override is requested.
        let resolution = if self.shadow_map_resolution > 0 {
            let max_res = most.clamp(1, 2048);
            self.shadow_map_resolution.clamp(256.min(max_res), max_res)
        } else if self.light.softness > 1e-4 {
            let wanted = (caster_side * 4.0 / self.light.softness).log2().floor();
            (wanted.min(16.0).exp2() as u32).clamp(LEAST.min(most), most)
        } else {
            most.max(1)
        };
        // Reserve 2 texels of margin so half-texel snapping never clips slice corners.
        let snap_guard = 1.0 / (1.0 - 2.0 / resolution.max(4) as f32);

        let mut cascades = [Cascade {
            matrix: Mat4::IDENTITY,
            texel: 1.0,
            slope: 1.0,
            apart: 1.0 / resolution as f32,
            split_depth: max_dist,
        }; CASCADE_COUNT];

        for (i, slice) in slices.iter().take(active).enumerate() {
            let side = quantize_extent(slice.raw_side * snap_guard);
            let texel = side / resolution as f32;

            // Clamp XY center toward caster bounds without losing any point in
            // (frustum_slice ∩ caster_bounds), then snap to whole texels.
            let half = side * 0.5 - texel;
            let clamp_axis = |f_c: f32, c_lo: f32, c_hi: f32, c_mid: f32| {
                let lo = c_lo + half;
                let hi = c_hi - half;
                if lo <= hi {
                    f_c.clamp(lo, hi)
                } else {
                    c_mid
                }
            };
            let center_xy = Vec2::new(
                clamp_axis(
                    slice.frustum_center.x,
                    caster_low.x,
                    caster_high.x,
                    caster_center.x,
                ),
                clamp_axis(
                    slice.frustum_center.y,
                    caster_low.y,
                    caster_high.y,
                    caster_center.y,
                ),
            );
            let snapped = (center_xy / texel).round() * texel;

            // Pull light-near back to include all upstream casters and extend
            // light-far to cover frustum receivers and projected ground shadows.
            let z_high = slice.frustum_high_z.max(caster_high.z);
            let z_low = slice.frustum_low_z.min(caster_low.z).min(receiver_low_z);
            let z_span = (z_high - z_low).max(0.0);
            let margin = z_span * 0.01 + 0.01;
            let depth = z_span + margin * 2.0;

            let fit = Mat4::from_translation(Vec3::new(0.0, 0.0, (z_high + margin) / depth))
                * Mat4::from_scale(Vec3::new(2.0 / side, 2.0 / side, -1.0 / depth))
                * Mat4::from_translation(Vec3::new(-snapped.x, -snapped.y, 0.0));

            let texel_step = if self.light.softness <= 1e-4 {
                0.5
            } else {
                (self.light.softness / (2.0 * texel)).clamp(0.5, 4.0)
            };
            cascades[i] = Cascade {
                matrix: fit * to_light,
                texel,
                slope: (side / (2.0 * depth)).powi(2),
                apart: texel_step / resolution as f32,
                split_depth: slice.split_depth,
            };
        }

        if active == 1 {
            let first = cascades[0];
            for slot in &mut cascades[1..] {
                *slot = first;
            }
        }

        Some(CascadeSet {
            cascades,
            resolution,
            active,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cube, OrbitCamera};
    use glam::Quat;

    fn sample_cube(position: Vec3, scale: Vec3) -> Cube {
        Cube {
            position,
            scale,
            rotation: Quat::from_rotation_y(0.7),
            ..Cube::default()
        }
    }

    #[test]
    fn the_shadow_view_holds_every_cube_nearest_the_light_first() {
        let mut scene = Scene3d {
            cubes: vec![
                sample_cube(Vec3::new(-3.0, 0.5, 1.0), Vec3::ONE),
                sample_cube(Vec3::new(4.0, 2.0, -2.0), Vec3::new(1.0, 3.0, 0.2)),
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
        assert!(soft.slope > 0.0);
        let blur = soft.apart * soft.texel * 2.0;
        assert!((blur - 0.2).abs() < 1e-3, "{blur}");
        scene.light.intensity = 0.0;
        assert!(scene.shadow_view(1024).is_none());
        scene.light.intensity = 1.0;
        scene.cubes.clear();
        assert!(scene.shadow_view(1024).is_none());
    }

    #[test]
    fn shadow_cascades_have_monotonic_splits_texels_and_valid_uniform_layout() {
        let mut scene = Scene3d {
            camera: OrbitCamera::looking(Vec3::new(0.0, 4.0, 12.0), Vec3::new(0.0, 1.0, -10.0)),
            cubes: vec![
                sample_cube(Vec3::new(0.0, 1.0, 8.0), Vec3::splat(1.0)),
                sample_cube(Vec3::new(-12.0, 1.0, -4.0), Vec3::splat(2.0)),
                sample_cube(Vec3::new(14.0, 2.0, -18.0), Vec3::splat(3.0)),
                sample_cube(Vec3::new(0.0, 3.0, -35.0), Vec3::splat(4.0)),
            ],
            ..Scene3d::default()
        };

        let set = scene.shadow_cascades(16.0 / 9.0, 1024).unwrap();
        assert_eq!(set.active, CASCADE_COUNT);
        assert_eq!(set.resolution, 1024);

        for i in 0..CASCADE_COUNT - 1 {
            assert!(
                set.cascades[i].split_depth < set.cascades[i + 1].split_depth,
                "split {i} ({}) must be < split {} ({})",
                set.cascades[i].split_depth,
                i + 1,
                set.cascades[i + 1].split_depth,
            );
            assert!(
                set.cascades[i].texel < set.cascades[i + 1].texel,
                "cascade {i} texel ({}) must be sharper than cascade {} ({})",
                set.cascades[i].texel,
                i + 1,
                set.cascades[i + 1].texel,
            );
        }
        assert!(set.cascades[0].texel * 2.0 < set.cascades[3].texel);

        // Verify uniform_floats exact 84-float packing layout.
        let floats = set.uniform_floats();
        assert_eq!(floats.len(), 84);
        for i in 0..CASCADE_COUNT {
            assert_eq!(
                &floats[i * 16..(i + 1) * 16],
                &set.cascades[i].matrix.to_cols_array()
            );
            assert_eq!(floats[64 + i], set.cascades[i].split_depth);
            assert_eq!(floats[68 + i * 4], 1.0);
            assert_eq!(floats[68 + i * 4 + 1], set.cascades[i].apart);
            assert_eq!(floats[68 + i * 4 + 2], set.cascades[i].texel);
            assert_eq!(floats[68 + i * 4 + 3], set.cascades[i].slope);
        }

        // Disabled / empty cases return None.
        assert!(scene.shadow_cascades(1.5, 0).is_none());
        scene.light.intensity = 0.0;
        assert!(scene.shadow_cascades(1.5, 1024).is_none());
        scene.light.intensity = 1.0;
        scene.light.toward = Vec3::ZERO;
        assert!(scene.shadow_cascades(1.5, 1024).is_none());
        scene.light.toward = Vec3::new(-0.6, 0.9, 0.6);
        scene.cubes.clear();
        assert!(scene.shadow_cascades(1.5, 1024).is_none());

        let empty = CascadeSet::empty_uniform_floats();
        assert_eq!(empty.len(), 84);
        assert_eq!(empty[68], 0.0);
    }

    #[test]
    fn cascade_zero_holds_near_casters_strictly_inside_clip_volume() {
        let camera = OrbitCamera::looking(Vec3::new(0.0, 2.0, 10.0), Vec3::new(0.0, 2.0, 0.0));
        // Near casters sitting squarely in front of the camera inside cascade 0,
        // plus far casters to spread out the cascade range.
        let near_cubes = [
            sample_cube(Vec3::new(0.0, 2.0, 8.0), Vec3::splat(0.6)),
            sample_cube(Vec3::new(-0.6, 1.8, 7.2), Vec3::splat(0.5)),
            sample_cube(Vec3::new(0.5, 2.3, 7.5), Vec3::splat(0.4)),
        ];
        let mut cubes = near_cubes.to_vec();
        cubes.push(sample_cube(Vec3::new(-15.0, 1.0, -25.0), Vec3::splat(3.0)));
        cubes.push(sample_cube(Vec3::new(15.0, 1.0, -30.0), Vec3::splat(3.0)));

        let mut scene = Scene3d {
            camera,
            cubes,
            ..Scene3d::default()
        };

        for toward in [
            Vec3::Y,
            Vec3::new(-0.6, 0.9, 0.6),
            Vec3::new(0.8, 0.4, -0.5),
            Vec3::new(-1.0, 0.3, 0.2),
        ] {
            scene.light.toward = toward;
            let set = scene.shadow_cascades(16.0 / 9.0, 1024).unwrap();
            let c0 = set.cascades[0];
            let view = scene.camera.view();

            for cube in &near_cubes {
                for corner in 0..8 {
                    let s = |bit: u32| if corner >> bit & 1 == 1 { 0.5 } else { -0.5 };
                    let world = cube.model().transform_point3(Vec3::new(s(0), s(1), s(2)));
                    let view_depth = -view.transform_point3(world).z;
                    assert!(
                        view_depth > 0.0 && view_depth < c0.split_depth,
                        "test fixture cube corner must lie in cascade 0 (depth {view_depth}, split {})",
                        c0.split_depth,
                    );
                    let clip = c0.matrix.project_point3(world);
                    assert!(
                        clip.x.abs() < 1.0 && clip.y.abs() < 1.0,
                        "near caster corner fell outside cascade 0 XY: {clip}",
                    );
                    assert!(
                        clip.z > 0.0 && clip.z < 1.0,
                        "near caster corner fell outside cascade 0 Z: {clip}",
                    );
                    let nearer = c0.matrix.project_point3(world + toward.normalize() * 0.01);
                    assert!(nearer.z < clip.z, "nearest to light must map toward z = 0");
                }
            }
        }
    }

    #[test]
    fn upstream_caster_behind_camera_stays_within_cascade_z_range() {
        // Camera at (0, 2, 0) looking down -Z; light shines from +Z/+Y (behind camera).
        let camera = OrbitCamera::looking(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.0, -10.0));
        let upstream = sample_cube(Vec3::new(0.0, 10.0, 18.0), Vec3::splat(2.0));
        let in_view = sample_cube(Vec3::new(0.0, 1.0, -6.0), Vec3::splat(2.0));
        let scene = Scene3d {
            camera,
            light: crate::Light {
                toward: Vec3::new(0.0, 0.5, 1.0),
                ..crate::Light::default()
            },
            cubes: vec![upstream.clone(), in_view],
            ..Scene3d::default()
        };

        let view = scene.camera.view();
        // Confirm the upstream cube really is behind the camera.
        assert!(-view.transform_point3(upstream.position).z < 0.0);

        let set = scene.shadow_cascades(16.0 / 9.0, 1024).unwrap();
        for (idx, cascade) in set.cascades.iter().enumerate() {
            for corner in 0..8 {
                let s = |bit: u32| if corner >> bit & 1 == 1 { 0.5 } else { -0.5 };
                let world = upstream
                    .model()
                    .transform_point3(Vec3::new(s(0), s(1), s(2)));
                let clip = cascade.matrix.project_point3(world);
                assert!(
                    clip.z >= 0.0 && clip.z <= 1.0,
                    "upstream caster corner escaped cascade {idx} depth range: z = {}",
                    clip.z,
                );
            }
        }
    }

    #[test]
    fn camera_small_translation_and_rotation_have_zero_subtexel_swimming() {
        let mut scene = Scene3d {
            camera: OrbitCamera::looking(Vec3::new(0.0, 5.0, 15.0), Vec3::new(0.0, 1.0, -5.0)),
            cubes: vec![
                sample_cube(Vec3::new(-25.0, 1.0, 20.0), Vec3::splat(2.0)),
                sample_cube(Vec3::new(25.0, 1.0, -25.0), Vec3::splat(2.0)),
                sample_cube(Vec3::new(0.0, 1.0, 8.0), Vec3::splat(1.0)),
            ],
            ..Scene3d::default()
        };

        let aspect = 16.0 / 9.0;
        let res = 1024;
        let before = scene.shadow_cascades(aspect, res).unwrap();

        // Small camera translation: texel coordinates of a fixed world point must
        // shift only by whole integers (zero fractional sub-texel swimming).
        scene.camera.target += Vec3::new(0.07, 0.03, -0.05);
        let after_move = scene.shadow_cascades(aspect, res).unwrap();

        let probe = Vec3::new(0.25, 1.1, 8.2);
        let to_texel = |m: Mat4| {
            let clip = m.project_point3(probe);
            Vec2::new(clip.x * 0.5 + 0.5, -clip.y * 0.5 + 0.5) * res as f32
        };

        for i in 0..CASCADE_COUNT {
            assert_eq!(
                before.cascades[i].texel, after_move.cascades[i].texel,
                "cascade {i} texel size drifted on small translation",
            );
            let delta =
                to_texel(after_move.cascades[i].matrix) - to_texel(before.cascades[i].matrix);
            let frac_x = (delta.x - delta.x.round()).abs();
            let frac_y = (delta.y - delta.y.round()).abs();
            assert!(
                frac_x < 1e-3 && frac_y < 1e-3,
                "cascade {i} had sub-texel swimming on small translation: delta = {delta}",
            );
        }

        // Camera rotation: bounding sphere keeps cascade texel size invariant.
        scene.camera.orbit(0.35, 0.12);
        let after_rot = scene.shadow_cascades(aspect, res).unwrap();
        for i in 0..CASCADE_COUNT {
            assert_eq!(
                after_move.cascades[i].texel, after_rot.cascades[i].texel,
                "cascade {i} texel size changed under camera rotation",
            );
        }
    }

    #[test]
    fn csm_wgsl_parses_and_validates_cleanly() {
        use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
        use rndr_render::{wgpu, EffectContext, Exporter, GpuEffect, GpuEffects};
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        struct CheckShader(Arc<AtomicBool>);
        impl GpuEffect for CheckShader {
            fn draw(&mut self, cx: &mut EffectContext<'_>) {
                // Validate standalone csm.wgsl with a harness calling every public function,
                // plus validate concatenation with viewport.wgsl + sky.wgsl for zero collisions.
                let standalone = concat!(
                    include_str!("csm.wgsl"),
                    r#"
@group(0) @binding(0) var<uniform> test_csm: CsmData;
@group(0) @binding(1) var test_shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var test_shadow_sampler: sampler_comparison;

@vertex
fn test_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i), 0.0, 0.0, 1.0);
}

@fragment
fn test_fs() -> @location(0) vec4<f32> {
    let lit = sunlight_csm(
        test_shadow_map,
        test_shadow_sampler,
        test_csm,
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(0.0, 0.0, 0.0),
        vec3<f32>(0.0, 1.0, 0.0),
        0.0,
        2.5,
    );
    let tint = cascade_debug_tint(test_csm, 2.5);
    return vec4<f32>(tint * lit, 1.0);
}
"#
                );
                let _ = cx
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("csm-standalone-check"),
                        source: wgpu::ShaderSource::Wgsl(standalone.into()),
                    });

                let combined = concat!(
                    include_str!("csm.wgsl"),
                    include_str!("tonemap.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("lamps.wgsl"),
                    include_str!("probes.wgsl"),
                    include_str!("lightmap.wgsl"),
                    include_str!("viewport.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("terrain.wgsl"),
                );
                let _ = cx
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("csm-combined-check"),
                        source: wgpu::ShaderSource::Wgsl(combined.into()),
                    });
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let _gpu_guard = crate::test_gpu_lock();
        let mut gpu = match Exporter::new() {
            Ok(gpu) => gpu,
            Err(_) => return,
        };
        let validated = Arc::new(AtomicBool::new(false));
        let mut app = App::new();
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(8.0, 8.0));
        let mut effects = GpuEffects::new();
        effects.insert(1, CheckShader(Arc::clone(&validated)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, 8, 8, 1.0)
            .expect("headless export should succeed");
        assert!(validated.load(Ordering::SeqCst));
    }

    #[test]
    fn low_sun_cascade_range_covers_long_ground_shadow() {
        // 1-unit cube on sky ground, camera at distance 4, sun 11 degrees above horizon (Sunset).
        let elev = 11.0_f32.to_radians();
        let toward = Vec3::new(0.0, elev.sin(), elev.cos());
        let mut scene = Scene3d {
            camera: OrbitCamera {
                target: Vec3::new(0.0, 0.5, 0.0),
                yaw: 0.0,
                pitch: 0.35,
                distance: 4.0,
                ..OrbitCamera::default()
            },
            floor: Floor::Plain,
            sky: Some(crate::Sky::new(crate::SkyKind::Sunset)),
            cubes: vec![Cube {
                position: Vec3::new(0.0, 0.5, 0.0),
                scale: Vec3::ONE,
                ..Cube::default()
            }],
            ..Scene3d::default()
        };
        scene.light.toward = toward;
        let set = scene.shadow_cascades(1.0, 2048).unwrap();
        let view = scene.camera.view();
        // Ground points 3.5 and 4.5 units behind the cube along -Z must fall within split_depth
        // and inside the shadow map clip volume (250-6).
        for back in [3.5_f32, 4.5] {
            let ground_pt = Vec3::new(0.0, 0.0, -back);
            let view_depth = -view.transform_point3(ground_pt).z;
            assert!(
                view_depth < set.cascades[set.active - 1].split_depth,
                "ground point at z=-{back} (depth {view_depth}) exceeded max split {}",
                set.cascades[set.active - 1].split_depth,
            );
            let clip = set.cascades[set.active - 1]
                .matrix
                .project_point3(ground_pt);
            assert!(
                clip.x.abs() < 1.0 && clip.y.abs() < 1.0 && clip.z > 0.0 && clip.z < 1.0,
                "ground point at z=-{back} clipped out of shadow map: {clip}",
            );
        }
    }

    #[test]
    fn softness_scales_smoothly_at_and_below_005_without_jump() {
        let mut scene = Scene3d {
            cubes: vec![Cube {
                position: Vec3::new(0.0, 0.5, 0.0),
                scale: Vec3::ONE,
                ..Cube::default()
            }],
            ..Scene3d::default()
        };
        scene.light.softness = 0.05;
        let at_05 = scene.shadow_cascades(1.0, 2048).unwrap();
        let blur_05 =
            at_05.cascades[0].apart * at_05.resolution as f32 * at_05.cascades[0].texel * 2.0;
        assert!(
            (blur_05 - 0.05).abs() < 0.015,
            "expected ~0.05 world blur at softness 0.05, got {blur_05} (res={}, texel={})",
            at_05.resolution,
            at_05.cascades[0].texel
        );

        scene.light.softness = 0.06;
        let at_06 = scene.shadow_cascades(1.0, 2048).unwrap();
        let blur_06 =
            at_06.cascades[0].apart * at_06.resolution as f32 * at_06.cascades[0].texel * 2.0;
        assert!(
            (blur_06 - 0.06).abs() < 0.015 && blur_06 > blur_05,
            "softness 0.05->0.06 jumped or failed to widen: {blur_05} -> {blur_06}",
        );
    }

    #[test]
    fn terrain_and_foliage_create_and_expand_shadow_cascades() {
        use crate::terrain::{Foliage, Terrain};

        // Terrain-only scene (no cubes or skins) must still produce active shadow cascades.
        let terrain = Terrain {
            foliage: Some(Foliage::default()),
            ..Terrain::default()
        };
        let scene = Scene3d {
            terrain: Some(terrain),
            ..Scene3d::default()
        };
        let csm = scene
            .shadow_cascades(1.0, 2048)
            .expect("terrain-only scene must produce shadow cascades");
        assert!(csm.active >= 1);
        assert!(
            csm.cascades[csm.active - 1].split_depth >= 30.0,
            "terrain cascades should cover terrain extent, got split {}",
            csm.cascades[csm.active - 1].split_depth
        );
    }

    #[test]
    fn opt_in_shadow_map_resolution_overrides_softness_and_clamps_to_limits() {
        let mut scene = Scene3d {
            cubes: vec![
                sample_cube(Vec3::new(0.0, 1.0, 0.0), Vec3::splat(2.0)),
                sample_cube(Vec3::new(6.0, 1.0, -6.0), Vec3::splat(2.0)),
            ],
            ..Scene3d::default()
        };
        scene.light.softness = 0.2;

        // Default (`shadow_map_resolution == 0`) uses Fold softness-derived resolution (< 2048).
        assert_eq!(scene.shadow_map_resolution, 0);
        let auto = scene.shadow_cascades(16.0 / 9.0, 2048).unwrap();
        assert!(
            auto.resolution < 2048,
            "expected softness-derived default resolution < 2048, got {}",
            auto.resolution
        );

        // Opt-in 2048 produces crisp 2048 cascades with half the texel size of 1024.
        scene.shadow_map_resolution = 1024;
        let res_1024 = scene.shadow_cascades(16.0 / 9.0, 2048).unwrap();
        assert_eq!(res_1024.resolution, 1024);

        scene.shadow_map_resolution = 2048;
        let res_2048 = scene.shadow_cascades(16.0 / 9.0, 2048).unwrap();
        assert_eq!(res_2048.resolution, 2048);
        assert!(
            res_2048.cascades[0].texel < res_1024.cascades[0].texel * 0.55,
            "2048 cascade texel ({}) should be ~half of 1024 texel ({})",
            res_2048.cascades[0].texel,
            res_1024.cascades[0].texel
        );

        // Clamps to [256, 2048] and respects hardware `most` cap.
        scene.shadow_map_resolution = 64;
        assert_eq!(
            scene.shadow_cascades(16.0 / 9.0, 2048).unwrap().resolution,
            256
        );
        scene.shadow_map_resolution = 4096;
        assert_eq!(
            scene.shadow_cascades(16.0 / 9.0, 2048).unwrap().resolution,
            2048
        );
        assert_eq!(
            scene.shadow_cascades(16.0 / 9.0, 1024).unwrap().resolution,
            1024
        );
    }
}
