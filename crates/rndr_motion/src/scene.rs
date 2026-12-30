//! What is in a scene, and where a viewport point lands in it.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use rndr_core::Color;
use rndr_paint::Scene;
use serde::{Deserialize, Serialize};

use crate::decals::WorldDecal;
use crate::document::{color, Look, Sky};
use crate::form::Form;
use crate::lightmap::SceneLightmap;
use crate::model::Model;
use crate::paint3d::PaintCanvas3d;
use crate::probes::LightProbe;
use crate::taa::TaaConfig;
use crate::terrain::Terrain;
use crate::vegetation::VegetationField;
use crate::volumetric::VolumetricAtmosphere;
use crate::water::WaterSurface;

/// Straight up or down has no yaw, so the camera stops just short of it.
const PITCH_LIMIT: f32 = 1.55;
/// The least distance from the target.
const NEAREST: f32 = 0.5;
const NEAR: f32 = 0.05;
const FAR: f32 = 200.0;

/// Kind of dynamic local light in a [`Scene3d`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalLightKind {
    /// Omnidirectional point light with smooth windowed inverse-square attenuation.
    Point,
    /// Directional spotlight with smooth inner and outer cone half-angles (in radians).
    Spot {
        /// Unit direction the spotlight points toward.
        direction: Vec3,
        /// Inner full-intensity cone half-angle in radians.
        inner_cone: f32,
        /// Outer zero-intensity cone half-angle in radians.
        outer_cone: f32,
    },
    /// Rectangular area light with representative-point specular and analytic diffuse.
    Area {
        /// Right tangent axis of the emitting rectangle (unit length).
        right: Vec3,
        /// Up tangent axis of the emitting rectangle (unit length).
        up: Vec3,
        /// Full width of the emitting rectangle in world units.
        width: f32,
        /// Full height of the emitting rectangle in world units.
        height: f32,
    },
}

/// A local physically based light source (point, spot, or rectangular area light).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocalLight {
    /// World-space position of the light.
    pub position: Vec3,
    /// Colour of the light.
    #[serde(with = "color")]
    pub color: Color,
    /// Luminous intensity (radiance scale).
    pub intensity: f32,
    /// Maximum attenuation range in world units (smoothly reaches zero at `range`).
    pub range: f32,
    /// Whether things in its way cast shadows. The most important lights do, as many as
    /// there is room for. A shape that glows doesn't hold back a light that is in it.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub shadows: bool,
    /// Geometry and angular distribution of this light.
    pub kind: LocalLightKind,
}

fn yes() -> bool {
    true
}

fn is_yes(own: &bool) -> bool {
    *own
}

impl LocalLight {
    /// The same light, which goes through everything. It is for a little light that only
    /// makes something less dark.
    pub fn without_shadows(self) -> Self {
        Self {
            shadows: false,
            ..self
        }
    }

    /// Creates an omnidirectional point light.
    pub fn point(position: Vec3, color: Color, intensity: f32, range: f32) -> Self {
        Self {
            position,
            color,
            intensity,
            range,
            shadows: true,
            kind: LocalLightKind::Point,
        }
    }

    /// Creates a spotlight aimed along `direction` with `inner_cone` and `outer_cone` half-angles (radians).
    pub fn spot(
        position: Vec3,
        direction: Vec3,
        color: Color,
        intensity: f32,
        range: f32,
        inner_cone: f32,
        outer_cone: f32,
    ) -> Self {
        Self {
            position,
            color,
            intensity,
            range,
            shadows: true,
            kind: LocalLightKind::Spot {
                direction: direction.normalize_or_zero(),
                inner_cone,
                outer_cone,
            },
        }
    }

    /// Creates a rectangular area light oriented by `right` and `up` tangent axes.
    #[allow(clippy::too_many_arguments)]
    pub fn area(
        position: Vec3,
        right: Vec3,
        up: Vec3,
        width: f32,
        height: f32,
        color: Color,
        intensity: f32,
        range: f32,
    ) -> Self {
        Self {
            position,
            color,
            intensity,
            range,
            shadows: true,
            kind: LocalLightKind::Area {
                right: right.normalize_or_zero(),
                up: up.normalize_or_zero(),
                width,
                height,
            },
        }
    }
}

/// Exponential height fog with Henyey-Greenstein sun in-scattering and optional volumetric shafts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fog {
    /// Optical density at [`Self::base_height`] (`0.0` disables height fog).
    pub density: f32,
    /// Exponential vertical falloff rate above [`Self::base_height`].
    pub height_falloff: f32,
    /// World-space Y height of peak fog density.
    pub base_height: f32,
    /// Forward sun in-scattering intensity (`0.0..=1.0`).
    pub inscattering: f32,
    /// Optional fog tint override; `None` inherits the sky horizon colour.
    #[serde(
        default,
        with = "crate::document::opt_color",
        skip_serializing_if = "Option::is_none"
    )]
    pub color: Option<Color>,
    /// Volumetric crepuscular light shaft strength (`0.0` disables shadow raymarch).
    pub shafts: f32,
}

impl Default for Fog {
    fn default() -> Self {
        Self {
            density: 0.035,
            height_falloff: 0.22,
            base_height: 0.0,
            inscattering: 0.45,
            color: None,
            shafts: 0.35,
        }
    }
}

/// How a viewport shades the scene: full physically based lighting, or an inspection pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    /// Full physically based lighting, shadows, IBL, and post-processing.
    #[default]
    Lit,
    /// Base surface colour without lighting or shadows.
    Unlit,
    /// Neutral clay shading for inspecting modeling silhouettes and bevels.
    Clay,
    /// World-space surface normals mapped to RGB.
    Normals,
    /// Surface roughness (green) and metallic (blue) channel inspection.
    Material,
    /// Screen-space ambient occlusion buffer visualization.
    AmbientOcclusion,
    /// Cascaded shadow map split tint overlay.
    Cascades,
    /// Wireframe edge overlay on shaded geometry.
    Wireframe,
}

impl ViewMode {
    /// Every viewport shading mode.
    pub const ALL: [Self; 8] = [
        Self::Lit,
        Self::Unlit,
        Self::Clay,
        Self::Normals,
        Self::Material,
        Self::AmbientOcclusion,
        Self::Cascades,
        Self::Wireframe,
    ];

    /// What people call it in the viewport toolbar.
    pub fn name(self) -> &'static str {
        match self {
            Self::Lit => "Lit",
            Self::Unlit => "Unlit",
            Self::Clay => "Clay",
            Self::Normals => "Normals",
            Self::Material => "Material",
            Self::AmbientOcclusion => "AO",
            Self::Cascades => "Cascades",
            Self::Wireframe => "Wireframe",
        }
    }

    /// Numeric code matching `viewport.wgsl`.
    #[cfg(feature = "viewport")]
    pub(crate) fn as_u32(self) -> u32 {
        match self {
            Self::Lit => 0,
            Self::Unlit => 1,
            Self::Clay => 2,
            Self::Normals => 3,
            Self::Material => 4,
            Self::AmbientOcclusion => 5,
            Self::Cascades => 6,
            Self::Wireframe => 7,
        }
    }
}

/// Filmic tone mapping curve applied during final HDR-to-display compositing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TonemapMode {
    /// Hybrid SDR-preserving AgX curve (default, matches the RNDR Fold baseline).
    #[default]
    PreserveSdr,
    /// Full Troy Sobotka AgX filmic curve with smooth highlight desaturation and grounded shadows.
    AgxFilmic,
    /// Fitted Stephen Hill / ACES filmic curve for crisp high-contrast cinematic grading.
    AcesFilmic,
}

impl TonemapMode {
    /// Numeric code matching `placed.post.z` in `viewport.wgsl`.
    #[cfg(feature = "viewport")]
    pub(crate) fn as_f32(self) -> f32 {
        match self {
            Self::PreserveSdr => 0.0,
            Self::AgxFilmic => 1.0,
            Self::AcesFilmic => 2.0,
        }
    }
}

/// Cinematic post-processing settings: Bokeh DoF, camera motion blur, lens effects, and color grading.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PostProcess {
    /// World-space distance to the camera's sharp focus plane (for Bokeh DoF).
    pub dof_focus_distance: f32,
    /// Depth-of-field aperture blur strength (`0.0` disables DoF).
    pub dof_aperture: f32,
    /// Maximum circle-of-confusion blur extent in pixels.
    pub dof_max_blur: f32,
    /// Camera motion blur shutter strength (`0.0` disables motion blur, `0.0..=1.0`).
    pub motion_blur: f32,
    /// Edge darkening vignette intensity (`0.0..=1.0`).
    pub vignette: f32,
    /// Radial RGB chromatic aberration dispersion (`0.0..=1.0`).
    pub chromatic_aberration: f32,
    /// Subtle animated film grain intensity (`0.0..=1.0`).
    pub film_grain: f32,
    /// Filmic contrast multiplier (`1.0` is neutral).
    pub contrast: f32,
    /// Colour saturation multiplier (`1.0` is neutral, `0.0` is monochrome).
    pub saturation: f32,
    /// White-balance colour temperature shift (`-1.0` cool blue to `+1.0` warm amber).
    pub temperature: f32,
    /// White-balance green/magenta tint shift (`-1.0` green to `+1.0` magenta).
    pub tint: f32,
    /// Shadow lift offset per RGB channel (`[0.0; 3]` is neutral).
    pub lift: [f32; 3],
    /// Midtone gamma multiplier per RGB channel (`[1.0; 3]` is neutral).
    pub gamma: [f32; 3],
    /// Highlight gain multiplier per RGB channel (`[1.0; 3]` is neutral).
    pub gain: [f32; 3],
    /// Frame seed / time for animated film grain.
    pub grain_time: f32,
}

impl Default for PostProcess {
    fn default() -> Self {
        Self::neutral()
    }
}

impl PostProcess {
    /// Neutral pass-through settings with zero active post-processing overhead.
    pub const fn neutral() -> Self {
        Self {
            dof_focus_distance: 5.0,
            dof_aperture: 0.0,
            dof_max_blur: 10.0,
            motion_blur: 0.0,
            vignette: 0.0,
            chromatic_aberration: 0.0,
            film_grain: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 0.0,
            tint: 0.0,
            lift: [0.0, 0.0, 0.0],
            gamma: [1.0, 1.0, 1.0],
            gain: [1.0, 1.0, 1.0],
            grain_time: 0.0,
        }
    }

    /// Subtle theatrical film look (gentle vignette, slight warmth, crisp contrast).
    pub const fn cinematic() -> Self {
        Self {
            vignette: 0.32,
            chromatic_aberration: 0.14,
            film_grain: 0.05,
            contrast: 1.08,
            saturation: 1.06,
            temperature: 0.08,
            gain: [1.03, 1.01, 0.98],
            ..Self::neutral()
        }
    }

    /// Shallow-depth-of-field portrait preset focused at `focus_distance` world units.
    pub const fn portrait_dof(focus_distance: f32) -> Self {
        Self {
            dof_focus_distance: focus_distance,
            dof_aperture: 0.65,
            dof_max_blur: 12.0,
            vignette: 0.25,
            contrast: 1.04,
            ..Self::neutral()
        }
    }

    /// Warm desaturated vintage film grade.
    pub const fn vintage() -> Self {
        Self {
            vignette: 0.45,
            chromatic_aberration: 0.22,
            film_grain: 0.14,
            contrast: 0.94,
            saturation: 0.78,
            temperature: 0.22,
            tint: -0.05,
            lift: [0.02, 0.015, 0.005],
            gamma: [1.02, 1.0, 0.95],
            gain: [1.04, 0.98, 0.90],
            ..Self::neutral()
        }
    }

    /// Returns `true` when every post-processing control is at its exact neutral identity.
    pub fn is_neutral(&self) -> bool {
        self.dof_aperture.abs() < 1e-4
            && self.motion_blur.abs() < 1e-4
            && self.vignette.abs() < 1e-4
            && self.chromatic_aberration.abs() < 1e-4
            && self.film_grain.abs() < 1e-4
            && (self.contrast - 1.0).abs() < 1e-4
            && (self.saturation - 1.0).abs() < 1e-4
            && self.temperature.abs() < 1e-4
            && self.tint.abs() < 1e-4
            && self.lift.iter().all(|v| v.abs() < 1e-4)
            && self.gamma.iter().all(|v| (*v - 1.0).abs() < 1e-4)
            && self.gain.iter().all(|v| (*v - 1.0).abs() < 1e-4)
    }
}

/// A camera, directional & local lights, atmosphere, terrain, and solid shapes.
/// Right-handed, Y up, with the floor at `y = 0`.
#[derive(Clone, Debug)]
pub struct Scene3d {
    /// Where it is seen from.
    pub camera: OrbitCamera,
    /// The key directional light.
    pub light: Light,
    /// Dynamic local lights (point, spot, and rectangular area lights).
    pub lights: Vec<LocalLight>,
    /// Every shape, in no particular order.
    pub cubes: Vec<Cube>,
    /// Every model. Bones among the shapes bend it.
    pub skins: Vec<Skin>,
    /// What the shapes stand on and cast shadows on.
    pub floor: Floor,
    /// What is behind everything. Without one, nothing is.
    pub sky: Option<Sky>,
    /// Optional exponential height fog with sun in-scattering and volumetric shafts.
    pub fog: Option<Fog>,
    /// Optional procedural or sculpted heightfield terrain (with optional foliage).
    pub terrain: Option<Terrain>,
    /// Small lights and dust in the air, in no particular order.
    pub sparks: Vec<Spark>,
    /// How the viewport shades the scene.
    pub view_mode: ViewMode,
    /// Screen-space ambient occlusion strength, from 0 (off) to 1 (full).
    pub ao_strength: f32,
    /// Screen-space reflection strength, from 0 (off) to 1 (full).
    pub ssr_strength: f32,
    /// Exposure compensation in EV stops (0.0 is neutral).
    pub exposure: f32,
    /// Cinematic post-processing settings (Bokeh DoF, motion blur, vignette, color grading).
    pub post: PostProcess,
    /// Signals a discontinuous camera cut on this frame so camera motion blur skips velocity from the prior frame.
    pub camera_cut: bool,
    /// Local L1 Spherical Harmonics irradiance and specular reflection probes (empty disables).
    pub probes: Vec<LightProbe>,
    /// Opt-in 3D raymarched volumetric clouds and drifting valley ground mist (`None` disables).
    pub volumetrics: Option<VolumetricAtmosphere>,
    /// Opt-in production HDR water surface with depth absorption, waves, caustics, foam, and wet sand (`None` disables).
    pub water: Option<WaterSurface>,
    /// Opt-in multi-species instanced vegetation and biome scatter field bound to [`Self::terrain`] (`None` disables).
    pub vegetation: Option<VegetationField>,
    /// Opt-in baked static scene lightmap for indirect bounce irradiance and contact occlusion (`None` disables).
    /// Static surfaces sample this lightmap while dynamic [`Self::skins`] characters rely on [`Self::probes`].
    pub lightmap: Option<SceneLightmap>,
    /// Opt-in world-space projected PBR decals (dirt, moss, wear, cracked stone, puddles) and CRPG ground rings (empty disables).
    pub decals: Vec<WorldDecal>,
    /// Opt-in 16-phase Halton Temporal Anti-Aliasing configuration (`None` disables).
    pub taa: Option<TaaConfig>,
    /// Opt-in PCSS contact-hardening soft penumbra shadow scale (`0.0` keeps Fold 5×5 tent PCF).
    pub soft_penumbra: f32,
    /// Opt-in screen-space contact shadow strength (`0.0` disables; `0.0..=1.0` grounds props and boots).
    pub contact_shadow_strength: f32,
    /// Opt-in filmic tone mapping curve ([`TonemapMode::PreserveSdr`] keeps the Fold baseline).
    pub tonemap: TonemapMode,
    /// Opt-in CSM shadow map cascade resolution in texels (`0` keeps Fold automatic resolution; non-zero clamps to `256..=2048`).
    pub shadow_map_resolution: u32,
}

impl Default for Scene3d {
    fn default() -> Self {
        Self {
            camera: OrbitCamera::default(),
            light: Light::default(),
            lights: Vec::new(),
            cubes: Vec::new(),
            skins: Vec::new(),
            floor: Floor::default(),
            sky: None,
            fog: None,
            terrain: None,
            sparks: Vec::new(),
            view_mode: ViewMode::Lit,
            ao_strength: 0.65,
            ssr_strength: 0.0,
            exposure: 0.0,
            post: PostProcess::neutral(),
            camera_cut: false,
            probes: Vec::new(),
            volumetrics: None,
            water: None,
            vegetation: None,
            lightmap: None,
            decals: Vec::new(),
            taa: None,
            soft_penumbra: 0.0,
            contact_shadow_strength: 0.0,
            tonemap: TonemapMode::PreserveSdr,
            shadow_map_resolution: 0,
        }
    }
}

/// Something small in the air, which always faces the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spark {
    /// Its middle.
    pub at: Vec3,
    /// How far it reaches from there.
    pub size: f32,
    /// Its colour, and how much of it there is.
    pub color: Color,
    /// How bright it is as a light, where 1 is as bright as its colour. At 0 it is
    /// a thing that the light of the scene falls on.
    pub glow: f32,
    /// What it looks like.
    pub speck: Speck,
    /// Radians it is turned by.
    pub turn: f32,
}

/// What a [`Spark`] looks like. The numbers match viewport.wgsl.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Speck {
    /// A round spot without an edge.
    #[default]
    Soft,
    /// With four points.
    Star,
    /// A scrap of paper. It tumbles as it turns.
    Flake,
}

/// A model in a scene.
#[derive(Clone, Debug)]
pub struct Skin {
    /// What it looks like.
    pub model: Arc<Model>,
    /// The index in [`Scene3d::cubes`] of each of its bones. One that is
    /// missing leaves the model out.
    pub bones: Vec<usize>,
    /// How strong each shape of the model is, as [`Document::morphs`](crate::Document::morphs)
    /// lists them, from 0 to 1. One that is missing is 0.
    pub morphs: Vec<f32>,
}

impl Skin {
    /// Where the boxes of its bones are.
    pub(crate) fn boxes(&self, cubes: &[Cube]) -> Option<Vec<Mat4>> {
        let boxes = self.bones.iter().map(|at| cubes.get(*at).map(Cube::model));
        let boxes: Vec<Mat4> = boxes.collect::<Option<_>>()?;
        (boxes.len() == self.model.bones.len()).then_some(boxes)
    }
}

/// The floor at `y = 0`. It is mostly clear and fades out far away.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Floor {
    /// Nothing, not even shadows.
    #[default]
    None,
    /// Only light and shadow, as for a finished picture.
    Plain,
    /// With lines to measure by.
    Grid,
}

impl Scene3d {
    /// The nearest shape under `point`.
    ///
    /// `point` runs from `[0, 0]` at the viewport's top left to `[1, 1]` at
    /// its bottom right. `aspect` is its width over its height.
    pub fn pick(&self, point: [f32; 2], aspect: f32) -> Option<Hit> {
        let (origin, direction) = self.camera.ray(point, aspect);
        let skins = self.skins.iter().filter_map(|skin| {
            let boxes = skin.boxes(&self.cubes)?;
            let (bone, distance) = skin.model.hit((&boxes, &skin.morphs), origin, direction)?;
            Some(Hit {
                cube: skin.bones[bone],
                face: Face::Front,
                uv: [0.5; 2],
                distance,
            })
        });
        self.cubes
            .iter()
            .enumerate()
            .filter_map(|(cube, c)| {
                let (face, uv, distance) = c.hit(origin, direction)?;
                Some(Hit {
                    cube,
                    face,
                    uv,
                    distance,
                })
            })
            .chain(skins)
            .min_by(|a, b| a.distance.total_cmp(&b.distance))
    }

    /// Pick a brush stroke or a grid of samples in viewport coordinates, in
    /// input order. Shares inverse transforms and deformed vertices only for
    /// this call. Misses retain their slot. See [`Self::pick`] for units.
    pub fn pick_many(&self, points: &[[f32; 2]], aspect: f32) -> Vec<Option<Hit>> {
        match points {
            [] => return Vec::new(),
            [point] => return vec![self.pick(*point, aspect)],
            _ => {}
        }
        let rays: Vec<_> = points.iter().map(|&p| self.camera.ray(p, aspect)).collect();
        let mut hits = vec![None; rays.len()];
        let consider = |slot: &mut Option<Hit>, hit: Hit| {
            if slot.is_none_or(|prev| hit.distance.total_cmp(&prev.distance).is_lt()) {
                *slot = Some(hit);
            }
        };
        for (cube, c) in self.cubes.iter().enumerate() {
            let Some(inverse) = c.pick_inverse() else {
                continue;
            };
            let start = inverse.transform_point3(rays[0].0);
            for ((_, way), slot) in rays.iter().zip(&mut hits) {
                if let Some((face, uv, distance)) =
                    c.local_hit(start, inverse.transform_vector3(*way))
                {
                    consider(
                        slot,
                        Hit {
                            cube,
                            face,
                            uv,
                            distance,
                        },
                    );
                }
            }
        }
        let mut bones = vec![None; rays.len()];
        for skin in &self.skins {
            let Some(boxes) = skin.boxes(&self.cubes) else {
                continue;
            };
            bones.fill(None);
            skin.model
                .hit_rays((&boxes, &skin.morphs), &rays, &mut bones);
            for (bone, slot) in bones.iter().zip(&mut hits) {
                if let Some((index, distance)) = *bone {
                    consider(
                        slot,
                        Hit {
                            cube: skin.bones[index],
                            face: Face::Front,
                            uv: [0.5; 2],
                            distance,
                        },
                    );
                }
            }
        }
        hits
    }
}

/// Where a ray met a shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// Index in [`Scene3d::cubes`]. On a model, it is the bone that moves the
    /// place most.
    pub cube: usize,
    /// The face it met. A model has none, and says [`Face::Front`].
    pub face: Face,
    /// Place on the face, `[0, 0]` at its canvas's top left and `[1, 1]` at
    /// its bottom right.
    pub uv: [f32; 2],
    /// Distance from the camera, in scene units.
    pub distance: f32,
}

/// A perspective or orthographic camera that circles a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitCamera {
    /// The point it looks at.
    pub target: Vec3,
    /// Radians around the Y axis. Zero looks from +Z.
    pub yaw: f32,
    /// Radians above the floor.
    pub pitch: f32,
    /// Distance from [`Self::target`].
    pub distance: f32,
    /// Vertical field of view in radians (used when [`Self::ortho_height`] is `None`).
    pub fov_y: f32,
    /// Width over height of a picture that always fits. A narrower viewport
    /// shows all of its width, and more above and below. Zero fits only the
    /// height.
    pub fit: f32,
    /// Optional orthographic viewport height in world units (`None` uses perspective projection).
    pub ortho_height: Option<f32>,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            yaw: 0.6,
            pitch: 0.4,
            distance: 4.0,
            fov_y: 0.7,
            fit: 0.0,
            ortho_height: None,
        }
    }
}

impl OrbitCamera {
    /// At `eye`, looking at `target`. The eye is exact. The target can end up
    /// nearer or further along the way it looks: straight up or down stops
    /// just short, and a target at the eye is taken to be in front, toward -Z.
    pub fn looking(eye: Vec3, target: Vec3) -> Self {
        let back = eye - target;
        let across = back.x.hypot(back.z);
        let mut camera = Self {
            target: Vec3::ZERO,
            yaw: back.x.atan2(back.z),
            pitch: back.y.atan2(across).clamp(-PITCH_LIMIT, PITCH_LIMIT),
            distance: back.length().max(NEAREST),
            ..Self::default()
        };
        camera.target = eye - camera.eye();
        camera
    }

    /// Turn by radians. The pitch stops before the poles.
    pub fn orbit(&mut self, yaw: f32, pitch: f32) {
        self.yaw = (self.yaw + yaw) % std::f32::consts::TAU;
        self.pitch = (self.pitch + pitch).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    }

    /// Slide the view so that what is at the target follows the pointer, which
    /// moved right and down by a share of the viewport's height.
    pub fn pan(&mut self, right: f32, down: f32) {
        let forward = (self.target - self.eye()).normalize_or_zero();
        let across = forward.cross(Vec3::Y).normalize_or_zero();
        let height = self
            .ortho_height
            .filter(|h| h.is_finite() && *h > 1e-3)
            .unwrap_or_else(|| 2.0 * self.distance * (self.fov_y * 0.5).tan());
        self.target += (across.cross(forward) * down - across * right) * height;
    }

    /// Multiply the distance (or orthographic height) by `factor`, inside a usable range.
    pub fn zoom(&mut self, factor: f32) {
        if let Some(ortho_h) = &mut self.ortho_height {
            *ortho_h = (*ortho_h * factor).clamp(1.0, 120.0);
        } else {
            self.distance = (self.distance * factor).clamp(NEAREST, 50.0);
        }
    }

    /// Where the camera is.
    pub fn eye(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        let back = Vec3::new(sin_yaw * cos_pitch, sin_pitch, cos_yaw * cos_pitch);
        self.target + back * self.distance
    }

    /// Half the height of what a viewport shows one unit away.
    pub(crate) fn half_height(&self, aspect: f32) -> f32 {
        (self.fov_y * 0.5).tan() * (self.fit / aspect).max(1.0)
    }

    /// World to view space, right-handed with Y up.
    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye(), self.target, Vec3::Y)
    }

    /// View to clip space, with depth from 0 to 1.
    pub fn projection(&self, aspect: f32) -> Mat4 {
        if let Some(ortho_h) = self.ortho_height.filter(|h| h.is_finite() && *h > 1e-3) {
            let half_h = ortho_h * 0.5 * (self.fit / aspect).max(1.0);
            let half_w = half_h * aspect;
            return Mat4::orthographic_rh(-half_w, half_w, -half_h, half_h, NEAR, FAR);
        }
        let fov_y = 2.0 * self.half_height(aspect).atan();
        Mat4::perspective_rh(fov_y, aspect, NEAR, FAR)
    }

    /// Near and far clip distances in scene units.
    #[cfg(feature = "viewport")]
    pub(crate) fn near_far(&self) -> (f32, f32) {
        (NEAR, FAR)
    }

    /// World to clip space, with depth from 0 to 1.
    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.view()
    }

    /// Origin and unit direction through `point`. See [`Scene3d::pick`].
    pub fn ray(&self, point: [f32; 2], aspect: f32) -> (Vec3, Vec3) {
        let eye = self.eye();
        let forward = (self.target - eye).normalize();
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward);
        if let Some(ortho_h) = self.ortho_height.filter(|h| h.is_finite() && *h > 1e-3) {
            let half_h = ortho_h * 0.5 * (self.fit / aspect).max(1.0);
            let x = (point[0] * 2.0 - 1.0) * half_h * aspect;
            let y = (1.0 - point[1] * 2.0) * half_h;
            return (eye + right * x + up * y, forward);
        }
        let half = self.half_height(aspect);
        let x = (point[0] * 2.0 - 1.0) * half * aspect;
        let y = (1.0 - point[1] * 2.0) * half;
        (eye, (forward + right * x + up * y).normalize())
    }
}

/// A light far enough away that its rays are parallel.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Light {
    /// From the scene toward the light. Any length but zero.
    pub toward: Vec3,
    /// Colour of the light.
    #[serde(with = "color")]
    pub color: Color,
    /// How strong it is. 1 lights a facing white surface to white.
    pub intensity: f32,
    /// Light that reaches every surface, as a share of white.
    pub ambient: f32,
    /// How far a shadow's edge blurs to each side, in the world.
    #[serde(default = "default_softness")]
    pub softness: f32,
}

fn default_softness() -> f32 {
    0.02
}

impl Light {
    /// Where it stands, in degrees: around from +Z toward +X, and up from the
    /// horizon.
    pub fn angles(&self) -> [f32; 2] {
        let Vec3 { x, y, z } = self.toward;
        [x.atan2(z).to_degrees(), y.atan2(x.hypot(z)).to_degrees()]
    }

    /// The same light, standing at [`angles`](Self::angles).
    pub fn at_angles(self, [around, up]: [f32; 2]) -> Self {
        let (sin_up, cos_up) = up.to_radians().sin_cos();
        let (sin, cos) = around.to_radians().sin_cos();
        // Never quite upright, or the way around would be lost.
        let out = cos_up.max(1e-5);
        Self {
            toward: Vec3::new(sin * out, sin_up, cos * out),
            ..self
        }
    }
}

impl Default for Light {
    fn default() -> Self {
        Self {
            toward: Vec3::new(-0.6, 0.9, 0.6),
            color: Color::WHITE,
            intensity: 0.8,
            ambient: 0.25,
            softness: default_softness(),
        }
    }
}

/// What a [`Cube`] looks like. Each fits a box one unit on each side.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// The whole box. It has all six faces.
    #[default]
    Cube,
    /// [`Face::Front`] goes all the way round it, with its middle at +Z and
    /// its top and bottom edges drawn together at the poles.
    Sphere,
    /// Standing on Y. [`Face::Front`] goes all the way round its side, with
    /// its middle at +Z. The ends are the round part of [`Face::Top`] and
    /// [`Face::Bottom`].
    Cylinder,
    /// Flat at `y = 0`, with no thickness. [`Face::Top`] is all of it, and
    /// shows through from below.
    Plane,
    /// One that someone made. See [`Form`].
    #[serde(with = "crate::form::shared")]
    Made(Arc<Form>),
    /// The box around what a bone of a model moves. It doesn't show, and has no
    /// faces.
    Bone,
}

impl Shape {
    /// Every shape there is without making one.
    pub const ALL: [Self; 4] = [Self::Cube, Self::Sphere, Self::Cylinder, Self::Plane];

    /// Whether `face` goes all the way round, so its left and right edges meet.
    pub fn wraps(&self, face: Face) -> bool {
        match self {
            Self::Sphere | Self::Cylinder => face == Face::Front,
            Self::Made(form) => form.wraps(face),
            Self::Cube | Self::Plane | Self::Bone => false,
        }
    }
}

/// A solid shape. It is a box unless [`Self::shape`] says otherwise.
#[derive(Clone, Debug)]
pub struct Cube {
    /// What it looks like.
    pub shape: Shape,
    /// Its centre.
    pub position: Vec3,
    /// Turn about its centre.
    pub rotation: Quat,
    /// Size along each of its own axes.
    pub scale: Vec3,
    /// Colour of the bare surface, which also shows through a canvas.
    pub color: Color,
    /// What the surface is like. That of the first bone of a [`Skin`] is for all of
    /// it. It can be faded here for a single frame, without changing any document.
    pub look: Look,
    /// Canvases, by the face they cover.
    pub canvases: BTreeMap<Face, FaceCanvas>,
    /// Multi-channel 3D PBR painted textures, by the face they cover.
    pub surface_paint: BTreeMap<Face, Arc<PaintCanvas3d>>,
}

impl Default for Cube {
    fn default() -> Self {
        Self {
            shape: Shape::Cube,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            color: Color::WHITE,
            look: Look::default(),
            canvases: BTreeMap::new(),
            surface_paint: BTreeMap::new(),
        }
    }
}

impl Cube {
    /// Its own space, where it spans −0.5 to 0.5, to the world.
    pub fn model(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.position)
    }

    /// Where a ray meets its outside, found in its own space.
    pub(crate) fn hit(&self, origin: Vec3, direction: Vec3) -> Option<(Face, [f32; 2], f32)> {
        let inverse = self.pick_inverse()?;
        // Not normalized, so distances along it are still world distances.
        let start = inverse.transform_point3(origin);
        let step = inverse.transform_vector3(direction);
        self.local_hit(start, step)
    }

    fn pick_inverse(&self) -> Option<Mat4> {
        if self.scale.min_element() <= 0.0 || matches!(self.shape, Shape::Bone) {
            return None;
        }
        Some(self.model().inverse())
    }

    fn local_hit(&self, start: Vec3, step: Vec3) -> Option<(Face, [f32; 2], f32)> {
        let (face, distance) = match &self.shape {
            Shape::Bone => return None,
            // It says itself where on the face that is.
            Shape::Made(form) => return form.hit(start, step),
            Shape::Cube => box_hit(start, step)?,
            Shape::Sphere => (Face::Front, round_hit(start, step)?),
            Shape::Cylinder => {
                let flat = Vec3::new(1.0, 0.0, 1.0);
                let side = round_hit(start * flat, step * flat)
                    .filter(|distance| (start.y + step.y * distance).abs() <= 0.5);
                let end = if step.y < 0.0 {
                    Face::Top
                } else {
                    Face::Bottom
                };
                let y = if step.y < 0.0 { 0.5 } else { -0.5 };
                let cap = level_hit(start, step, y)
                    .filter(|distance| ((start + step * distance) * flat).length() <= 0.5);
                // The ray is outside until it enters, so only one can be met.
                side.map(|distance| (Face::Front, distance))
                    .or(cap.map(|distance| (end, distance)))?
            }
            Shape::Plane => {
                let distance = level_hit(start, step, 0.0)?;
                let at = start + step * distance;
                (at.x.abs().max(at.z.abs()) <= 0.5).then_some((Face::Top, distance))?
            }
        };
        let at = start + step * distance;
        Some((face, self.shape.uv(face, at), distance))
    }
}

/// The side of the box a ray enters by.
fn box_hit(start: Vec3, step: Vec3) -> Option<(Face, f32)> {
    Face::ALL
        .into_iter()
        .filter_map(|face| {
            let [right, up, normal] = face.axes();
            let toward = step.dot(normal);
            if toward >= 0.0 {
                return None;
            }
            let distance = (0.5 - start.dot(normal)) / toward;
            let at = start + step * distance;
            let inside = at.dot(right).abs() <= 0.5 && at.dot(up).abs() <= 0.5;
            (distance > 0.0 && inside).then_some((face, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Where a ray enters the ball about the origin that is one unit across.
fn round_hit(start: Vec3, step: Vec3) -> Option<f32> {
    let speed = step.length_squared();
    if speed <= 0.0 {
        return None;
    }
    // From the point nearest the middle, since squares of far starts would
    // lose too many digits.
    let nearest = -start.dot(step) / speed;
    let room = 0.25 - (start + step * nearest).length_squared();
    let distance = nearest - (room.max(0.0) / speed).sqrt();
    (room >= 0.0 && distance > 0.0).then_some(distance)
}

/// Where a ray comes to a height.
fn level_hit(start: Vec3, step: Vec3, y: f32) -> Option<f32> {
    let distance = (y - start.y) / step.y;
    (distance.is_finite() && distance > 0.0).then_some(distance)
}

impl Shape {
    /// The place on `face` of a point on the surface, in the shape's own space.
    /// The viewport's shader puts canvases where this says.
    fn uv(&self, face: Face, at: Vec3) -> [f32; 2] {
        if self.wraps(face) {
            let around = 0.5 + at.x.atan2(at.z) / std::f32::consts::TAU;
            let down = match self {
                Self::Sphere => (at.y * 2.0).clamp(-1.0, 1.0).acos() / std::f32::consts::PI,
                _ => 0.5 - at.y,
            };
            return [around, down];
        }
        let [right, up, _] = face.axes();
        [0.5 + at.dot(right), 0.5 - at.dot(up)]
    }
}

/// A side of a [`Cube`], named as seen from +Z before it is turned. A
/// [`Shape`] says which it has, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Face {
    /// +Z.
    Front,
    /// −Z.
    Back,
    /// +X.
    Right,
    /// −X.
    Left,
    /// +Y.
    Top,
    /// −Y.
    Bottom,
}

impl Face {
    /// Every face.
    pub const ALL: [Self; 6] = [
        Self::Front,
        Self::Back,
        Self::Right,
        Self::Left,
        Self::Top,
        Self::Bottom,
    ];

    /// Right, up and outward for someone looking straight at the face.
    pub(crate) fn axes(self) -> [Vec3; 3] {
        let (right, up) = match self {
            Self::Front => (Vec3::X, Vec3::Y),
            Self::Back => (Vec3::NEG_X, Vec3::Y),
            Self::Right => (Vec3::NEG_Z, Vec3::Y),
            Self::Left => (Vec3::Z, Vec3::Y),
            Self::Top => (Vec3::X, Vec3::NEG_Z),
            Self::Bottom => (Vec3::X, Vec3::Z),
        };
        [right, up, right.cross(up)]
    }
}

/// A canvas stretched over a face.
///
/// To change it, record a new [`Scene`] and replace this. The viewport repaints
/// when `scene` is a different allocation, so an unchanged canvas costs
/// nothing.
#[derive(Clone, Debug)]
pub struct FaceCanvas {
    /// The recorded canvas.
    pub scene: Arc<Scene>,
    /// The part of it that covers the face, from the origin, in canvas units.
    pub size: [f32; 2],
    /// Texture pixels per canvas unit.
    pub scale: f32,
}

impl FaceCanvas {
    /// `scene` over a `width` by `height` canvas, at 2 pixels a unit.
    pub fn new(scene: Scene, width: f32, height: f32) -> Self {
        Self {
            scene: Arc::new(scene),
            size: [width, height],
            scale: 2.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_picked_point_projects_back_to_where_it_was_picked() {
        let mut scene = Scene3d::default();
        scene.cubes.push(Cube {
            position: Vec3::new(0.2, -0.1, 0.3),
            rotation: Quat::from_euler(glam::EulerRot::YXZ, 0.5, 0.3, -0.2),
            scale: Vec3::new(1.5, 0.8, 1.1),
            ..Cube::default()
        });
        scene.camera.target = scene.cubes[0].position;
        let aspect = 1.6;
        let mut faces = std::collections::BTreeSet::new();
        for turn in 0..12 {
            scene.camera.yaw = turn as f32 * 0.55;
            scene.camera.pitch = (turn as f32 - 6.0) * 0.2;
            for point in [[0.5, 0.5], [0.46, 0.55], [0.55, 0.47]] {
                let hit = scene
                    .pick(point, aspect)
                    .expect("the cube fills the middle");
                faces.insert(hit.face);
                let [right, up, normal] = hit.face.axes();
                let local = right * (hit.uv[0] - 0.5) + up * (0.5 - hit.uv[1]) + normal * 0.5;
                let clip = scene.camera.view_projection(aspect)
                    * scene.cubes[0].model()
                    * local.extend(1.0);
                assert!(close(clip.x / clip.w * 0.5 + 0.5, point[0]), "{hit:?}");
                assert!(close(0.5 - clip.y / clip.w * 0.5, point[1]), "{hit:?}");
            }
        }
        assert_eq!(faces.len(), 6, "the camera went all the way round");
    }

    #[test]
    fn the_nearest_cube_wins_and_empty_space_misses() {
        let mut scene = Scene3d::default();
        scene.camera.yaw = 0.0;
        scene.camera.pitch = 0.0;
        for z in [-2.0, 0.0] {
            scene.cubes.push(Cube {
                position: Vec3::Z * z,
                ..Cube::default()
            });
        }
        let hit = scene.pick([0.5, 0.5], 1.0).unwrap();
        assert_eq!((hit.cube, hit.face), (1, Face::Front));
        assert!(close(hit.distance, 3.5));
        assert_eq!(scene.pick([0.02, 0.02], 1.0), None);
    }

    #[test]
    fn canvas_uv_starts_at_the_top_left() {
        let mut scene = Scene3d::default();
        scene.camera.yaw = 0.0;
        scene.camera.pitch = 0.0;
        scene.cubes.push(Cube::default());
        let hit = scene.pick([0.4, 0.45], 1.0).unwrap();
        assert!(hit.uv[0] < 0.5 && hit.uv[1] < 0.5, "{hit:?}");
    }

    #[test]
    fn the_camera_stops_before_the_poles() {
        let mut camera = OrbitCamera::default();
        camera.orbit(0.0, 100.0);
        assert!(camera.view_projection(1.0).is_finite());
        assert!(camera.ray([0.5, 0.5], 1.0).1.is_finite());
    }

    #[test]
    fn a_camera_made_from_two_points_is_never_broken() {
        let eye = Vec3::new(1.0, 2.0, 3.0);
        for target in [
            Vec3::ZERO,
            eye,
            eye + Vec3::Y,
            eye - Vec3::Y * 9.0,
            eye * 1.000_001,
        ] {
            let camera = OrbitCamera::looking(eye, target);
            assert!(camera.eye().distance(eye) < 1e-4, "{target}");
            assert!(camera.view_projection(1.5).is_finite());
            let (_, toward) = camera.ray([0.5, 0.5], 1.5);
            assert!(toward.is_finite());
            if let Some(way) = (target - eye).try_normalize() {
                assert!(toward.distance(way) < 0.03, "{target}: {toward} {way}");
            }
        }
        let was = OrbitCamera::default();
        let again = OrbitCamera::looking(was.eye(), was.target);
        assert!(again.target.distance(was.target) < 1e-5);
    }

    #[test]
    fn a_picture_that_fits_is_the_same_in_a_narrow_viewport() {
        let film = OrbitCamera::default();
        let wide = 16.0 / 9.0;
        let shown = OrbitCamera { fit: wide, ..film };
        for x in [0.0, 0.3, 1.0] {
            let (_, film_ray) = film.ray([x, 0.5], wide);
            let (_, shown_ray) = shown.ray([x, 0.5], 1.2);
            assert!(film_ray.distance(shown_ray) < 1e-5);
        }
        // The film's top edge is inside, below the viewport's.
        let top = 0.5 - 0.5 * 1.2 / wide;
        let (_, film_ray) = film.ray([0.2, 0.0], wide);
        let (_, shown_ray) = shown.ray([0.2, top], 1.2);
        assert!(film_ray.distance(shown_ray) < 1e-5);
        // A viewport that is wide enough changes nothing.
        assert_eq!(shown.ray([0.2, 0.1], 2.0), film.ray([0.2, 0.1], 2.0));
    }

    #[test]
    fn a_light_keeps_its_way_around_even_overhead() {
        let light = Light::default();
        for around in [-170.0, -45.0, 0.0, 90.0] {
            for up in [-60.0, 0.0, 30.0, 90.0] {
                let [a, u] = light.at_angles([around, up]).angles();
                assert!((a - around).abs() < 0.01, "{a} {around}");
                assert!((u - up).abs() < 0.01, "{u} {up}");
            }
        }
        assert!(light.at_angles([90.0, 0.0]).toward.x > 0.99);
    }

    /// A point on a face, in the shape's own space.
    fn spot(shape: &Shape, face: Face, [u, v]: [f32; 2]) -> Vec3 {
        let [right, up, out] = face.axes();
        let flat = right * (u - 0.5) + up * (0.5 - v);
        let (sin, cos) = ((u - 0.5) * std::f32::consts::TAU).sin_cos();
        match (shape, face) {
            (Shape::Sphere, _) => {
                let (r, y) = (v * std::f32::consts::PI).sin_cos();
                Vec3::new(sin * r, y, cos * r) * 0.5
            }
            (Shape::Cylinder, Face::Front) => Vec3::new(sin * 0.5, 0.5 - v, cos * 0.5),
            (Shape::Plane, _) => flat,
            _ => flat + out * 0.5,
        }
    }

    /// Whether a point is inside, grown or shrunk a little.
    fn holds(shape: &Shape, at: Vec3, grown: f32) -> bool {
        let half = 0.5 + grown;
        let boxed = at.abs().max_element() <= half;
        match shape {
            Shape::Cube => boxed,
            Shape::Sphere => at.length() <= half,
            Shape::Cylinder => at.y.abs() <= half && at.x.hypot(at.z) <= half,
            Shape::Plane => boxed && at.y.abs() <= grown.max(0.0),
            Shape::Bone | Shape::Made(_) => false,
        }
    }

    #[test]
    fn every_shape_is_hit_where_it_is_and_not_where_its_box_is() {
        let aspect = 1.4;
        for shape in [Shape::Sphere, Shape::Cylinder, Shape::Plane] {
            let cube = Cube {
                shape: shape.clone(),
                position: Vec3::new(0.2, -0.1, 0.3),
                rotation: Quat::from_euler(glam::EulerRot::YXZ, 0.5, 0.6, -0.4),
                scale: Vec3::new(1.8, 0.7, 1.1),
                ..Cube::default()
            };
            let (model, into) = (cube.model(), cube.model().inverse());
            let mut scene = Scene3d::default();
            scene.camera.target = cube.position;
            scene.cubes.push(cube);
            let mut faces = std::collections::BTreeSet::new();
            let (mut hits, mut misses) = (0, 0);
            for turn in 0..10 {
                scene.camera.yaw = turn as f32 * 0.65;
                scene.camera.pitch = (turn as f32 - 4.5) * 0.3;
                for i in 0..400 {
                    let point = [
                        0.25 + (i % 20) as f32 * 0.025,
                        0.25 + (i / 20) as f32 * 0.025,
                    ];
                    let (eye, along) = scene.camera.ray(point, aspect);
                    let on_ray = |d: f32| into.transform_point3(eye + along * d);
                    if let Some(hit) = scene.pick(point, aspect) {
                        hits += 1;
                        faces.insert(hit.face);
                        let at = spot(&shape, hit.face, hit.uv);
                        assert!(
                            at.distance(on_ray(hit.distance)) < 2e-3,
                            "{shape:?} {hit:?}"
                        );
                        let clip = scene.camera.view_projection(aspect) * model * at.extend(1.0);
                        assert!((clip.x / clip.w * 0.5 + 0.5 - point[0]).abs() < 2e-3);
                        assert!((0.5 - clip.y / clip.w * 0.5 - point[1]).abs() < 2e-3);
                        // Nothing of it is nearer.
                        assert!(!holds(&shape, on_ray(hit.distance - 0.02), -1e-3));
                    } else if shape == Shape::Plane {
                        let at = on_ray(-on_ray(0.0).y / (on_ray(1.0).y - on_ray(0.0).y));
                        misses += 1;
                        assert!(!holds(&shape, at.with_y(0.0), -1e-3), "{at}");
                    } else {
                        misses += 1;
                        let inside =
                            (0..800).any(|d| holds(&shape, on_ray(d as f32 * 0.01), -2e-3));
                        assert!(!inside, "{shape:?} {point:?}");
                    }
                }
            }
            assert!(hits > 300 && misses > 300, "{shape:?} {hits} {misses}");
            let want: &[Face] = match shape {
                Shape::Cylinder => &[Face::Front, Face::Top, Face::Bottom],
                Shape::Plane => &[Face::Top],
                _ => &[Face::Front],
            };
            assert_eq!(faces.into_iter().collect::<Vec<_>>(), want, "{shape:?}");
        }
    }

    #[test]
    fn a_shape_squashed_almost_flat_is_still_hit() {
        for shape in Shape::ALL {
            let mut scene = Scene3d::default();
            scene.cubes.push(Cube {
                shape,
                scale: Vec3::new(1.0, 0.001, 1.0),
                ..Cube::default()
            });
            let hit = scene.pick([0.5, 0.5], 1.0).expect("it is in the middle");
            assert!((hit.distance - 4.0).abs() < 0.01, "{hit:?}");
        }
    }

    #[test]
    fn photoreal_opt_in_fields_default_to_fold_baseline() {
        assert_eq!(TonemapMode::default(), TonemapMode::PreserveSdr);
        let scene = Scene3d::default();
        assert_eq!(scene.contact_shadow_strength, 0.0);
        assert_eq!(scene.tonemap, TonemapMode::PreserveSdr);
        assert_eq!(scene.shadow_map_resolution, 0);

        for mode in [
            TonemapMode::PreserveSdr,
            TonemapMode::AgxFilmic,
            TonemapMode::AcesFilmic,
        ] {
            let json = serde_json::to_string(&mode).expect("serialize TonemapMode");
            let decoded: TonemapMode =
                serde_json::from_str(&json).expect("deserialize TonemapMode");
            assert_eq!(decoded, mode);
        }
    }
}
