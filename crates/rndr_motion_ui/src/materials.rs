//! Studio UI procedural PBR material presets and curated local lighting rigs.

use rndr_core::Color;
use rndr_motion::glam::Vec3;
pub(crate) use rndr_motion::MaterialPreset;
use rndr_motion::{LocalLight, LocalLightKind};

// Studio lighting rig colours.
const THREE_POINT_KEY: Color = Color::rgb(1.0, 0.92, 0.80); // design-lint: Studio lighting rig colour.
const THREE_POINT_FILL: Color = Color::rgb(0.72, 0.84, 1.0); // design-lint: Studio lighting rig colour.
const THREE_POINT_RIM: Color = Color::rgb(0.94, 0.97, 1.0); // design-lint: Studio lighting rig colour.

const NEON_CYAN: Color = Color::rgb(0.10, 0.90, 1.0); // design-lint: Studio lighting rig colour.
const NEON_MAGENTA: Color = Color::rgb(1.0, 0.16, 0.72); // design-lint: Studio lighting rig colour.
const NEON_OVERHEAD: Color = Color::rgb(0.82, 0.86, 1.0); // design-lint: Studio lighting rig colour.

const TORCH_PRIMARY: Color = Color::rgb(1.0, 0.56, 0.18); // design-lint: Studio lighting rig colour.
const TORCH_SECONDARY: Color = Color::rgb(1.0, 0.44, 0.12); // design-lint: Studio lighting rig colour.
const TORCH_BOUNCE: Color = Color::rgb(0.96, 0.74, 0.54); // design-lint: Studio lighting rig colour.

/// Curated multi-light studio rigs positioned around the active scene target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum LightingRig {
    /// Scene sun and sky only, with no local lights.
    #[default]
    SunOnly,
    /// Warm key area light, cool fill area light, and crisp rim spotlight.
    ThreePoint,
    /// Dual cyan/magenta rim spotlights paired with a soft overhead area panel.
    NeonRim,
    /// Dual warm amber torch point lights with a soft overhead bounce fill.
    WarmTorch,
}

impl LightingRig {
    /// All selectable lighting rigs in cycling order.
    pub(crate) const ALL: [Self; 4] = [
        Self::SunOnly,
        Self::ThreePoint,
        Self::NeonRim,
        Self::WarmTorch,
    ];

    /// Short display label for Studio UI buttons.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::SunOnly => "Sun",
            Self::ThreePoint => "3-Point",
            Self::NeonRim => "Neon",
            Self::WarmTorch => "Torch",
        }
    }

    /// Cycles to the next lighting rig in [`Self::ALL`], wrapping back to [`Self::SunOnly`].
    pub(crate) fn next(self) -> Self {
        let index = Self::ALL.iter().position(|&rig| rig == self).unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    /// Identifies the matching studio lighting rig for `lights`, if any.
    pub(crate) fn match_lights(lights: &[LocalLight]) -> Option<Self> {
        if lights.is_empty() {
            return Some(Self::SunOnly);
        }
        let (mut points, mut spots, mut areas) = (0usize, 0usize, 0usize);
        for light in lights {
            match light.kind {
                LocalLightKind::Point => points += 1,
                LocalLightKind::Spot { .. } => spots += 1,
                LocalLightKind::Area { .. } => areas += 1,
            }
        }
        match (points, spots, areas) {
            (0, 1, 2) => Some(Self::ThreePoint),
            (0, 2, 1) => Some(Self::NeonRim),
            (2, 0, 1) => Some(Self::WarmTorch),
            _ => None,
        }
    }

    /// Emits the rig's [`LocalLight`] list arranged around `target`.
    pub(crate) fn lights(self, target: Vec3) -> Vec<LocalLight> {
        let center = if target.is_finite() {
            target
        } else {
            Vec3::ZERO
        };
        match self {
            Self::SunOnly => Vec::new(),
            Self::ThreePoint => vec![
                // Warm key softbox (front-right, elevated).
                aimed_area(
                    center + Vec3::new(3.2, 3.0, 2.8),
                    center,
                    2.2,
                    1.6,
                    THREE_POINT_KEY,
                    34.0,
                    18.0,
                ),
                // Cool fill softbox (front-left, softer intensity).
                aimed_area(
                    center + Vec3::new(-3.6, 1.8, 2.2),
                    center,
                    2.6,
                    1.8,
                    THREE_POINT_FILL,
                    14.0,
                    18.0,
                ),
                // Crisp back-rim spotlight separating the silhouette.
                aimed_spot(
                    center + Vec3::new(-1.8, 3.2, -3.4),
                    center,
                    THREE_POINT_RIM,
                    42.0,
                    18.0,
                    0.28,
                    0.58,
                ),
            ],
            Self::NeonRim => vec![
                // Cyan rim spotlight (back-left).
                aimed_spot(
                    center + Vec3::new(-3.4, 2.2, -2.4),
                    center,
                    NEON_CYAN,
                    44.0,
                    18.0,
                    0.30,
                    0.62,
                ),
                // Magenta rim spotlight (back-right).
                aimed_spot(
                    center + Vec3::new(3.4, 2.0, -2.4),
                    center,
                    NEON_MAGENTA,
                    44.0,
                    18.0,
                    0.30,
                    0.62,
                ),
                // Soft overhead studio panel.
                aimed_area(
                    center + Vec3::new(0.0, 4.4, 0.8),
                    center,
                    3.0,
                    2.0,
                    NEON_OVERHEAD,
                    18.0,
                    18.0,
                ),
            ],
            Self::WarmTorch => vec![
                // Primary warm amber torch point light.
                LocalLight::point(
                    center + Vec3::new(-2.4, 1.8, 1.6),
                    TORCH_PRIMARY,
                    22.0,
                    14.0,
                ),
                // Secondary deeper amber torch point light on the opposite side.
                LocalLight::point(
                    center + Vec3::new(2.5, 1.4, -1.5),
                    TORCH_SECONDARY,
                    18.0,
                    14.0,
                ),
                // Soft warm bounce fill overhead.
                aimed_area(
                    center + Vec3::new(0.0, 3.4, 2.4),
                    center,
                    2.8,
                    1.8,
                    TORCH_BOUNCE,
                    10.0,
                    16.0,
                ),
            ],
        }
    }
}

/// Constructs a rectangular area light at `position` whose emitting normal
/// (`right.cross(up)`) faces directly toward `target`.
fn aimed_area(
    position: Vec3,
    target: Vec3,
    width: f32,
    height: f32,
    color: Color,
    intensity: f32,
    range: f32,
) -> LocalLight {
    let forward = (target - position).try_normalize().unwrap_or(Vec3::NEG_Y);
    let ref_up = if forward.y.abs() < 0.99 {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let right = ref_up.cross(forward).normalize();
    let up = forward.cross(right).normalize();
    LocalLight::area(position, right, up, width, height, color, intensity, range)
}

/// Constructs a spotlight at `position` aimed directly toward `target`.
fn aimed_spot(
    position: Vec3,
    target: Vec3,
    color: Color,
    intensity: f32,
    range: f32,
    inner_cone: f32,
    outer_cone: f32,
) -> LocalLight {
    let direction = (target - position).try_normalize().unwrap_or(Vec3::NEG_Y);
    LocalLight::spot(
        position, direction, color, intensity, range, inner_cone, outer_cone,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rndr_motion::{Cube, Face, FaceCanvas};
    use rndr_paint::Scene;

    use super::*;

    #[test]
    fn material_preset_next_cycles_through_all_six_variants() {
        let mut preset = MaterialPreset::default();
        assert_eq!(preset, MaterialPreset::None);

        let expected_names = ["Bare", "Brick", "Metal", "Stone", "Wood", "Rust"];
        for (&expected, &expected_name) in MaterialPreset::ALL.iter().zip(expected_names.iter()) {
            assert_eq!(preset, expected);
            assert_eq!(preset.is_none(), preset == MaterialPreset::None);
            assert_eq!(preset.name(), expected_name);
            assert_eq!(preset.graph().is_some(), preset != MaterialPreset::None);
            preset = preset.next();
        }
        assert_eq!(preset, MaterialPreset::None);
    }

    #[test]
    fn material_preset_surface_bakes_caches_and_preserves_cube_canvases() {
        assert!(MaterialPreset::None.surface().is_none());

        let mut baked_surfaces = Vec::new();
        for &preset in &MaterialPreset::ALL[1..] {
            let first = preset.surface().expect("procedural preset should bake");
            let second = preset
                .surface()
                .expect("cached procedural preset should be returned");
            assert_eq!(first.width(), 128);
            assert_eq!(first.height(), 128);
            assert!(
                Arc::ptr_eq(&first, &second),
                "preset {preset:?} should return identical cached Arc"
            );
            for prev in &baked_surfaces {
                assert!(
                    !Arc::ptr_eq(&first, prev),
                    "distinct presets must not share cached surfaces"
                );
            }
            baked_surfaces.push(first);
        }

        let mut cube = Cube::default();
        let canvas = FaceCanvas::new(Scene::default(), 4.0, 4.0);
        let original_scene = Arc::clone(&canvas.scene);
        cube.canvases.insert(Face::Front, canvas);

        let expected = MaterialPreset::WoodPlanks.surface().unwrap();
        for face in Face::ALL {
            cube.surface_paint.insert(face, Arc::clone(&expected));
        }
        assert_eq!(cube.surface_paint.len(), Face::ALL.len());
        for face in Face::ALL {
            let painted = cube
                .surface_paint
                .get(&face)
                .expect("every cube face should receive procedural surface paint");
            assert!(Arc::ptr_eq(painted, &expected));
        }
        let kept_canvas = cube
            .canvases
            .get(&Face::Front)
            .expect("2D canvas on front face must be preserved");
        assert!(Arc::ptr_eq(&kept_canvas.scene, &original_scene));
    }

    #[test]
    fn lighting_rig_next_cycles_and_emits_valid_target_centered_lights() {
        let mut rig = LightingRig::default();
        assert_eq!(rig, LightingRig::SunOnly);

        let expected_names = ["Sun", "3-Point", "Neon", "Torch"];
        for (&expected, &expected_name) in LightingRig::ALL.iter().zip(expected_names.iter()) {
            assert_eq!(rig, expected);
            assert_eq!(rig.name(), expected_name);
            rig = rig.next();
        }
        assert_eq!(rig, LightingRig::SunOnly);

        let target = Vec3::new(10.0, -2.5, 6.25);
        assert!(LightingRig::SunOnly.lights(target).is_empty());
        assert_eq!(
            LightingRig::match_lights(&LightingRig::SunOnly.lights(target)),
            Some(LightingRig::SunOnly)
        );
        let custom = [LocalLight::point(Vec3::Y, Color::WHITE, 5.0, 10.0)];
        assert_eq!(LightingRig::match_lights(&custom), None);

        for &active_rig in &[
            LightingRig::ThreePoint,
            LightingRig::NeonRim,
            LightingRig::WarmTorch,
        ] {
            let at_origin = active_rig.lights(Vec3::ZERO);
            let at_target = active_rig.lights(target);
            assert!(!at_target.is_empty(), "{active_rig:?} should emit lights");
            assert_eq!(at_origin.len(), at_target.len());
            assert_eq!(LightingRig::match_lights(&at_target), Some(active_rig));

            let mut points = 0;
            let mut spots = 0;
            let mut areas = 0;

            for (origin_light, light) in at_origin.iter().zip(at_target.iter()) {
                assert!(light.position.is_finite());
                assert!(light.intensity.is_finite() && light.intensity > 0.0);
                assert!(light.range.is_finite() && light.range > 0.0);
                assert!(light.color.r.is_finite() && (0.0..=1.0).contains(&light.color.r));
                assert!(light.color.g.is_finite() && (0.0..=1.0).contains(&light.color.g));
                assert!(light.color.b.is_finite() && (0.0..=1.0).contains(&light.color.b));
                assert!(
                    light.position.distance(target) < light.range,
                    "{active_rig:?} light must reach target"
                );
                assert!(
                    ((light.position - origin_light.position) - target).length() < 1e-4,
                    "{active_rig:?} light must be positioned relative to target"
                );

                let to_target = (target - light.position).normalize();
                match light.kind {
                    LocalLightKind::Point => points += 1,
                    LocalLightKind::Spot {
                        direction,
                        inner_cone,
                        outer_cone,
                    } => {
                        spots += 1;
                        assert!(direction.is_finite());
                        assert!((direction.length() - 1.0).abs() < 1e-4);
                        assert!(inner_cone.is_finite() && inner_cone > 0.0);
                        assert!(outer_cone.is_finite() && outer_cone > inner_cone);
                        assert!(
                            direction.dot(to_target) > 0.99,
                            "{active_rig:?} spotlight should aim toward target"
                        );
                    }
                    LocalLightKind::Area {
                        right,
                        up,
                        width,
                        height,
                    } => {
                        areas += 1;
                        assert!(right.is_finite() && up.is_finite());
                        assert!((right.length() - 1.0).abs() < 1e-4);
                        assert!((up.length() - 1.0).abs() < 1e-4);
                        assert!(right.dot(up).abs() < 1e-4);
                        assert!(width.is_finite() && width > 0.0);
                        assert!(height.is_finite() && height > 0.0);
                        let emitter_normal = right.cross(up);
                        assert!(
                            emitter_normal.dot(to_target) > 0.99,
                            "{active_rig:?} area light must face toward target"
                        );
                    }
                }
            }

            match active_rig {
                LightingRig::ThreePoint => assert_eq!((points, spots, areas), (0, 1, 2)),
                LightingRig::NeonRim => assert_eq!((points, spots, areas), (0, 2, 1)),
                LightingRig::WarmTorch => assert_eq!((points, spots, areas), (2, 0, 1)),
                LightingRig::SunOnly => unreachable!(),
            }
        }
    }
}
