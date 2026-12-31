//! Auto-fit asset cameras and a cinematic `scene3d` look for compiled assets.
//!
//! Studio QA previously used a fixed orbit (`target.y = 0.72`, `distance = 2.85`)
//! that cropped tall figures and left small props tiny. These helpers fit the
//! camera to mesh bounds and light the asset with the same night / ACES / AO
//! path used by cinematic scene renders.

use std::sync::Arc;

use glam::Vec3;
use rndr_core::Color;
use rndr_motion::{
    Cube, Floor, Fog, Light, LocalLight, Look, Model, OrbitCamera, PostProcess, Project, Scene3d,
    Shape, Sky, SkyKind, Spark, Speck, TonemapMode,
};

/// Named camera views for a compiled asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetView {
    /// Camera on +Z looking at the figure centre.
    Front,
    /// Three-quarter view from +X/+Z.
    ThreeQuarter,
}

/// Fits an [`OrbitCamera`] so `bounds` fills the frame with a small margin.
pub fn fit_asset_camera(bounds: [Vec3; 2], view: AssetView, aspect: f32) -> OrbitCamera {
    let [min_p, max_p] = bounds;
    let size = (max_p - min_p).max(Vec3::splat(1e-3));
    let center = (min_p + max_p) * 0.5;
    let radius = size.length() * 0.5;
    let fov_y = 32.0_f32.to_radians();
    let aspect = if aspect.is_finite() && aspect > 0.1 {
        aspect
    } else {
        16.0 / 9.0
    };
    let fit_height = size.y.max(size.x / aspect).max(size.z / aspect);
    let distance = ((fit_height * 0.5) / (fov_y * 0.5).tan() * 1.18)
        .max(radius * 1.35)
        .max(0.55);
    let (yaw, pitch) = match view {
        AssetView::Front => (0.0, 0.06),
        AssetView::ThreeQuarter => (0.62, 0.10),
    };
    OrbitCamera {
        target: center,
        yaw,
        pitch,
        distance,
        fov_y,
        fit: aspect,
        ortho_height: None,
    }
}

/// Axis-aligned bounds of a mesh position buffer.
pub fn mesh_bounds(positions: &[Vec3]) -> Option<[Vec3; 2]> {
    let mut iter = positions.iter().copied();
    let first = iter.next()?;
    let mut min_p = first;
    let mut max_p = first;
    for p in iter {
        min_p = min_p.min(p);
        max_p = max_p.max(p);
    }
    Some([min_p, max_p])
}

/// Builds a cinematic night scene that auto-fits `glb` for `view`.
///
/// The look matches the Tokyo scene path: night sky, ACES, AO `0.9`, exposure
/// `0.55`, height fog, wet ground, and local fill lights. The camera is fitted
/// to the model rather than a fixed studio orbit.
pub fn cinematic_asset_scene(
    glb: Vec<u8>,
    view: AssetView,
    aspect: f32,
) -> Result<Scene3d, String> {
    let model = Arc::new(Model::read(glb)?);
    let size = model.size();
    let bounds = [
        Vec3::new(-size.x * 0.5, 0.0, -size.z * 0.5),
        Vec3::new(size.x * 0.5, size.y, size.z * 0.5),
    ];
    let camera = fit_asset_camera(bounds, view, aspect);

    let mut project = Project::default();
    project
        .add_model(model, "HeroAsset", Vec3::ZERO)
        .map_err(|err| format!("failed to place asset model: {err:?}"))?;
    let mut scene = project.document().scene(0.0, camera);

    let mut sky = Sky::new(SkyKind::Night);
    sky.top = Color::rgb(0.015, 0.02, 0.05); // design-lint: cinematic night sky
    sky.horizon = Color::rgb(0.12, 0.10, 0.16); // design-lint: cinematic night sky
    sky.ground = Color::rgb(0.03, 0.03, 0.04); // design-lint: cinematic night sky
    sky.fog = 0.12;
    scene.sky = Some(sky);
    scene.light = Light {
        toward: Vec3::new(0.20, 1.0, 0.35).normalize(),
        color: Color::rgb(0.56, 0.61, 1.0), // design-lint: cinematic night key
        intensity: 0.28,
        ambient: 0.34,
        softness: 0.04,
    };
    scene.lights = vec![
        LocalLight::spot(
            Vec3::new(1.6, 2.8, 2.2),
            Vec3::new(-0.35, -0.75, -0.45),
            Color::rgb(1.0, 0.78, 0.62), // design-lint: warm key fill
            28.0,
            16.0,
            0.28,
            0.78,
        ),
        LocalLight::spot(
            Vec3::new(-2.4, 2.2, -1.4),
            Vec3::new(0.55, -0.35, 0.45),
            Color::rgb(0.35, 0.55, 1.0), // design-lint: cool rim
            26.0,
            16.0,
            0.32,
            0.90,
        ),
        LocalLight::point(
            Vec3::new(0.15, 1.55, 1.8),
            Color::rgb(1.0, 0.62, 0.42), // design-lint: warm fill
            3.6,
            7.0,
        )
        .without_shadows(),
        LocalLight::point(
            Vec3::new(-1.4, 0.55, 1.2),
            Color::rgb(0.95, 0.22, 0.18), // design-lint: neon bounce
            4.2,
            5.5,
        )
        .without_shadows(),
    ];
    scene.floor = Floor::None;
    scene.ao_strength = 0.9;
    scene.ssr_strength = 0.72;
    scene.exposure = 0.55;
    scene.tonemap = TonemapMode::AcesFilmic;
    scene.contact_shadow_strength = 0.45;
    scene.fog = Some(Fog {
        density: 0.019,
        height_falloff: 0.04,
        base_height: 0.0,
        inscattering: 0.35,
        color: Some(Color::rgb(0.25, 0.22, 0.37)), // design-lint: night fog
        shafts: 0.15,
    });
    scene.post = PostProcess {
        vignette: 0.28,
        film_grain: 0.018,
        contrast: 1.06,
        saturation: 1.05,
        ..PostProcess::neutral()
    };
    scene.cubes.push(Cube {
        shape: Shape::Cube,
        position: Vec3::new(0.0, -0.04, 0.0),
        scale: Vec3::new(8.0, 0.08, 8.0),
        color: Color::rgb(0.05, 0.05, 0.06), // design-lint: wet asphalt
        look: Look {
            metallic: 0.12,
            roughness: Some(0.08),
            shine: 0.92,
            ..Look::default()
        },
        ..Cube::default()
    });
    scene.sparks = rain_sparks(camera.target, 720);
    Ok(scene)
}

fn rain_sparks(center: Vec3, count: usize) -> Vec<Spark> {
    let mut sparks = Vec::with_capacity(count);
    for i in 0..count {
        let u = hash_unit(i as u32, 17);
        let v = hash_unit(i as u32, 91);
        let w = hash_unit(i as u32, 53);
        sparks.push(Spark {
            at: Vec3::new(
                center.x + (u - 0.5) * 6.0,
                0.2 + v * 4.4,
                center.z + (w - 0.5) * 6.0,
            ),
            size: 0.012 + hash_unit(i as u32, 7) * 0.018,
            color: Color::rgb(0.62, 0.70, 0.82), // design-lint: rain streak
            glow: 0.08,
            speck: Speck::Soft,
            turn: 0.35,
        });
    }
    sparks
}

fn hash_unit(index: u32, salt: u32) -> f32 {
    let mut n = index
        .wrapping_mul(747_796_405)
        .wrapping_add(salt.wrapping_mul(2_891_336_453));
    n = (n ^ (n >> 16)).wrapping_mul(0x7feb_352d);
    (n & 0x00FF_FFFF) as f32 / 16_777_215.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tall_figure_camera_contains_full_height() {
        let bounds = [Vec3::new(-0.4, 0.0, -0.3), Vec3::new(0.4, 2.4, 0.3)];
        let camera = fit_asset_camera(bounds, AssetView::Front, 16.0 / 9.0);
        assert!((camera.target.y - 1.2).abs() < 1e-4);
        let half_fov = (camera.fov_y * 0.5).tan();
        let visible_height = 2.0 * camera.distance * half_fov;
        assert!(
            visible_height > 2.4,
            "visible height {visible_height} cropped a 2.4 m figure"
        );
        assert!(camera.distance > 2.85 || visible_height > 2.4);
    }

    #[test]
    fn small_prop_camera_pulls_in() {
        let bounds = [Vec3::new(-0.08, 0.0, -0.08), Vec3::new(0.08, 0.22, 0.08)];
        let camera = fit_asset_camera(bounds, AssetView::ThreeQuarter, 1.0);
        assert!(
            camera.distance < 1.4,
            "small prop stayed too far: {}",
            camera.distance
        );
        assert!((camera.target.y - 0.11).abs() < 1e-4);
    }
}
