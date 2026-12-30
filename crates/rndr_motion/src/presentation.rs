//! First-person / third-person presentation rig, stair/slope traversal,
//! interaction prompts, and camera-relative animation layer weights.

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::scene::OrbitCamera;

/// Default head/eye height ratio relative to a character's total height.
const EYE_HEIGHT_RATIO: f32 = 0.88;

/// Minimum distance written into [`OrbitCamera`] so view and pick rays stay well-defined
/// even in zero-distance first-person mode.
const MIN_ORBIT_CAMERA_DISTANCE: f32 = 0.5;

/// Safe pitch clamp matching [`OrbitCamera`] pole avoidance.
const ORBIT_POLE_LIMIT: f32 = 1.55;

/// Maximum upper-body pitch aim angle in radians (~69 degrees).
const MAX_AIM_PITCH: f32 = 1.2;

/// Maximum upper-body yaw twist angle relative to the pelvis in radians (~77 degrees).
const MAX_AIM_YAW: f32 = 1.35;

/// Default sticky hysteresis bonus used by [`InteractionScanner`].
const DEFAULT_HYSTERESIS_BONUS: f32 = 0.12;

/// Exponential smoothing factor for rate `rate` over timestep `dt`.
#[inline]
fn exp_alpha(rate: f32, dt: f32) -> f32 {
    if dt <= 0.0 || !dt.is_finite() || rate <= 0.0 {
        return 0.0;
    }
    (1.0 - (-rate * dt).exp()).clamp(0.0, 1.0)
}

/// Wraps an angle in radians into `[-PI, PI]`.
#[inline]
fn wrap_angle(angle: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    angle - (angle / tau).round() * tau
}

/// Computes the surface slope angle in degrees from a surface normal.
#[inline]
fn slope_angle_degrees(normal: Vec3) -> f32 {
    let n = normal.normalize_or_zero();
    if n.length_squared() < 1e-6 {
        return 0.0;
    }
    n.y.clamp(-1.0, 1.0).acos().to_degrees()
}

/// Active camera perspective mode for [`PresentationCamera`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerspectiveMode {
    /// Zero-distance camera mounted at the character's eyes.
    FirstPerson,
    /// Trailing camera behind and slightly above the character.
    ThirdPerson,
    /// Tighter shoulder-offset camera suited for aiming or interaction.
    OverShoulder,
    /// Unconstrained orbit camera detached from character facing.
    FreeOrbit,
    /// Tighter cinematic framing preset for scripted camera beats.
    Cutscene,
}

/// Parameter bundle describing a camera perspective preset.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PerspectivePreset {
    /// Semantic perspective mode represented by this preset.
    pub mode: PerspectiveMode,
    /// Nominal arm distance behind the look pivot (`0.0` in first-person).
    pub distance: f32,
    /// Horizontal right (`x`) and vertical (`y`) offset relative to the head pivot.
    pub shoulder_offset: Vec2,
    /// Vertical field of view in degrees.
    pub fov_degrees: f32,
    /// Minimum and maximum pitch angles in radians (`[min, max]`).
    pub pitch_limits: [f32; 2],
    /// Whether the character body should align its yaw with camera look direction.
    pub body_follows_camera_yaw: bool,
    /// Distance below which the local character head mesh should be hidden.
    pub hide_head_distance: f32,
    /// Walk head-bob displacement amplitude in world units (`0.0` disables bob).
    pub bob_amplitude: f32,
    /// Walk head-bob stride cycle frequency in Hertz.
    pub bob_frequency: f32,
}

impl Default for PerspectivePreset {
    fn default() -> Self {
        Self::third_person()
    }
}

impl PerspectivePreset {
    /// Standard first-person camera preset mounted at eye level.
    pub const fn first_person() -> Self {
        Self {
            mode: PerspectiveMode::FirstPerson,
            distance: 0.0,
            shoulder_offset: Vec2::ZERO,
            fov_degrees: 72.0,
            pitch_limits: [-1.42, 1.42],
            body_follows_camera_yaw: true,
            hide_head_distance: 0.38,
            bob_amplitude: 0.032,
            bob_frequency: 1.85,
        }
    }

    /// Standard third-person follow camera preset.
    pub const fn third_person() -> Self {
        Self {
            mode: PerspectiveMode::ThirdPerson,
            distance: 2.8,
            shoulder_offset: Vec2::new(0.0, -0.08),
            fov_degrees: 55.0,
            pitch_limits: [-0.85, 1.25],
            body_follows_camera_yaw: false,
            hide_head_distance: 0.38,
            bob_amplitude: 0.012,
            bob_frequency: 1.75,
        }
    }

    /// Close over-the-shoulder aiming and exploration camera preset.
    pub const fn over_shoulder() -> Self {
        Self {
            mode: PerspectiveMode::OverShoulder,
            distance: 1.85,
            shoulder_offset: Vec2::new(0.42, -0.04),
            fov_degrees: 48.0,
            pitch_limits: [-1.05, 1.20],
            body_follows_camera_yaw: true,
            hide_head_distance: 0.38,
            bob_amplitude: 0.016,
            bob_frequency: 1.80,
        }
    }

    /// Wide free-orbit inspection camera preset.
    pub const fn free_orbit() -> Self {
        Self {
            mode: PerspectiveMode::FreeOrbit,
            distance: 3.6,
            shoulder_offset: Vec2::new(0.0, -0.12),
            fov_degrees: 55.0,
            pitch_limits: [-1.35, 1.45],
            body_follows_camera_yaw: false,
            hide_head_distance: 0.38,
            bob_amplitude: 0.0,
            bob_frequency: 0.0,
        }
    }

    /// Narrow-FOV cinematic cutscene camera preset without head-bob.
    pub const fn cutscene() -> Self {
        Self {
            mode: PerspectiveMode::Cutscene,
            distance: 2.4,
            shoulder_offset: Vec2::new(0.22, -0.05),
            fov_degrees: 42.0,
            pitch_limits: [-1.20, 1.20],
            body_follows_camera_yaw: false,
            hide_head_distance: 0.35,
            bob_amplitude: 0.0,
            bob_frequency: 0.0,
        }
    }
}

/// Smoothing and wall-avoidance tuning for [`PresentationCamera`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraTransitionConfig {
    /// Exponential smoothing rate for preset transitions (higher responds faster).
    pub damping: f32,
    /// Padding radius kept between the camera eye and blocking geometry.
    pub collision_radius: f32,
    /// Fast exponential pull-in rate when geometry obstructs the camera arm.
    pub collision_pull_in_speed: f32,
    /// Smooth exponential recovery rate when an obstruction clears.
    pub collision_recover_speed: f32,
}

impl Default for CameraTransitionConfig {
    fn default() -> Self {
        Self {
            damping: 12.0,
            collision_radius: 0.18, // design-lint: 3D camera wall-collision sphere radius in meters.
            collision_pull_in_speed: 28.0,
            collision_recover_speed: 6.0,
        }
    }
}

/// Per-frame evaluated output from [`PresentationCamera::update`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraRigOutput {
    /// Scene camera matching [`Self::eye`], [`Self::forward`], and [`Self::fov_degrees`].
    pub camera: OrbitCamera,
    /// Exact world-space camera eye position.
    pub eye: Vec3,
    /// Unit world-space direction the camera is looking along.
    pub forward: Vec3,
    /// Unit world-space camera right vector in the horizontal plane.
    pub right: Vec3,
    /// Current vertical field of view in degrees.
    pub fov_degrees: f32,
    /// Whether the local character's head mesh should be hidden to avoid near-clipping.
    pub hide_local_head: bool,
    /// Smooth first-person blend factor (`0.0` third-person to `1.0` first-person).
    pub fp_weight: f32,
}

/// Smoothly transitioning first-person / third-person presentation camera rig.
#[derive(Clone, Debug)]
pub struct PresentationCamera {
    current: PerspectivePreset,
    target: PerspectivePreset,
    transition: CameraTransitionConfig,
    distance: f32,
    shoulder_offset: Vec2,
    fov_degrees: f32,
    hide_head_distance: f32,
    bob_amplitude: f32,
    bob_frequency: f32,
    yaw: f32,
    pitch: f32,
    effective_distance: f32,
    collision_ratio: f32,
    bob_phase: f32,
    bob_blend: f32,
    fp_weight: f32,
    blend_progress: f32,
    reduced_motion: bool,
}

impl Default for PresentationCamera {
    fn default() -> Self {
        Self::new(PerspectivePreset::third_person())
    }
}

impl PresentationCamera {
    /// Creates a new presentation camera initialized directly at `initial`.
    pub fn new(initial: PerspectivePreset) -> Self {
        Self::with_transition(initial, CameraTransitionConfig::default())
    }

    /// Creates a new presentation camera with custom [`CameraTransitionConfig`].
    pub fn with_transition(initial: PerspectivePreset, transition: CameraTransitionConfig) -> Self {
        let initial_fp = if initial.mode == PerspectiveMode::FirstPerson {
            1.0
        } else {
            0.0
        };
        let initial_pitch = 0.0_f32.clamp(
            initial.pitch_limits[0].min(initial.pitch_limits[1]),
            initial.pitch_limits[0].max(initial.pitch_limits[1]),
        );
        Self {
            current: initial,
            target: initial,
            transition,
            distance: initial.distance.max(0.0),
            shoulder_offset: initial.shoulder_offset,
            fov_degrees: initial.fov_degrees,
            hide_head_distance: initial.hide_head_distance.max(0.0),
            bob_amplitude: initial.bob_amplitude.max(0.0),
            bob_frequency: initial.bob_frequency.max(0.0),
            yaw: 0.0,
            pitch: initial_pitch,
            effective_distance: initial.distance.max(0.0),
            collision_ratio: 1.0,
            bob_phase: 0.0,
            bob_blend: 0.0,
            fp_weight: initial_fp,
            blend_progress: 1.0,
            reduced_motion: false,
        }
    }

    /// Begins a smooth transition to `preset`.
    pub fn set_mode(&mut self, preset: PerspectivePreset) {
        if self.target == preset {
            return;
        }
        self.current = PerspectivePreset {
            mode: self.target.mode,
            distance: self.distance,
            shoulder_offset: self.shoulder_offset,
            fov_degrees: self.fov_degrees,
            pitch_limits: self.target.pitch_limits,
            body_follows_camera_yaw: self.target.body_follows_camera_yaw,
            hide_head_distance: self.hide_head_distance,
            bob_amplitude: self.bob_amplitude,
            bob_frequency: self.bob_frequency,
        };
        self.target = preset;
        self.blend_progress = 0.0;
    }

    /// Cycles through `ThirdPerson -> OverShoulder -> FirstPerson -> ThirdPerson`.
    ///
    /// Modes outside the primary play cycle (`FreeOrbit`, `Cutscene`) return to `ThirdPerson`.
    pub fn cycle_mode(&mut self) {
        let next = match self.target.mode {
            PerspectiveMode::ThirdPerson => PerspectivePreset::over_shoulder(),
            PerspectiveMode::OverShoulder => PerspectivePreset::first_person(),
            PerspectiveMode::FirstPerson
            | PerspectiveMode::FreeOrbit
            | PerspectiveMode::Cutscene => PerspectivePreset::third_person(),
        };
        self.set_mode(next);
    }

    /// Applies relative look rotation in radians, clamping pitch to the active preset limits.
    pub fn apply_look(&mut self, yaw_delta: f32, pitch_delta: f32) {
        if yaw_delta.is_finite() {
            self.yaw = wrap_angle(self.yaw + yaw_delta);
        }
        if pitch_delta.is_finite() {
            let [min_p, max_p] = self.active_pitch_limits();
            self.pitch = (self.pitch + pitch_delta).clamp(min_p, max_p);
        }
    }

    /// Sets absolute camera yaw and pitch in radians, clamping pitch to the active limits.
    pub fn set_angles(&mut self, yaw: f32, pitch: f32) {
        if yaw.is_finite() {
            self.yaw = wrap_angle(yaw);
        }
        if pitch.is_finite() {
            let [min_p, max_p] = self.active_pitch_limits();
            self.pitch = pitch.clamp(min_p, max_p);
        }
    }

    /// Enables or disables reduced-motion mode, zeroing walk head-bob and sway when `true`.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
        if reduced {
            self.bob_blend = 0.0;
        }
    }

    /// Returns whether reduced-motion mode is enabled.
    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    /// Returns the active target [`PerspectiveMode`].
    pub fn mode(&self) -> PerspectiveMode {
        self.target.mode
    }

    /// Returns the active target [`PerspectivePreset`].
    pub fn target_preset(&self) -> PerspectivePreset {
        self.target
    }

    /// Returns the transition and wall-avoidance configuration.
    pub fn transition_config(&self) -> &CameraTransitionConfig {
        &self.transition
    }

    /// Returns a mutable reference to the transition and wall-avoidance configuration.
    pub fn transition_config_mut(&mut self) -> &mut CameraTransitionConfig {
        &mut self.transition
    }

    /// Returns the current camera yaw in radians.
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// Returns the current camera pitch in radians.
    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    /// Returns the current collision-adjusted camera arm distance.
    pub fn effective_distance(&self) -> f32 {
        self.effective_distance
    }

    /// Returns transition blend progress in `0.0..=1.0`.
    pub fn blend_progress(&self) -> f32 {
        self.blend_progress
    }

    /// Returns whether the active target preset couples character yaw to camera yaw.
    pub fn body_follows_camera_yaw(&self) -> bool {
        self.target.body_follows_camera_yaw
    }

    /// Advances the presentation camera by `dt` seconds and resolves wall collision pullback.
    ///
    /// `ray_cast(origin, dir, max_dist)` should return the nearest solid hit distance along
    /// the unit ray `dir` up to `max_dist`, if any.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        dt: f32,
        anchor_feet: Vec3,
        character_height: f32,
        horizontal_speed: f32,
        on_ground: bool,
        mut ray_cast: impl FnMut(Vec3, Vec3, f32) -> Option<f32>,
    ) -> CameraRigOutput {
        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        let height = if character_height.is_finite() && character_height > 0.1 {
            character_height
        } else {
            1.75
        };
        let speed = if horizontal_speed.is_finite() {
            horizontal_speed.max(0.0)
        } else {
            0.0
        };

        // 1. Smoothly blend camera rig parameters toward target preset.
        let blend_alpha = exp_alpha(self.transition.damping, dt);
        let target_distance = self.target.distance.max(0.0);
        let target_fp = if self.target.mode == PerspectiveMode::FirstPerson {
            1.0
        } else {
            0.0
        };

        self.distance += (target_distance - self.distance) * blend_alpha;
        self.shoulder_offset = self
            .shoulder_offset
            .lerp(self.target.shoulder_offset, blend_alpha);
        self.fov_degrees += (self.target.fov_degrees - self.fov_degrees) * blend_alpha;
        self.hide_head_distance +=
            (self.target.hide_head_distance.max(0.0) - self.hide_head_distance) * blend_alpha;
        self.bob_amplitude +=
            (self.target.bob_amplitude.max(0.0) - self.bob_amplitude) * blend_alpha;
        self.bob_frequency +=
            (self.target.bob_frequency.max(0.0) - self.bob_frequency) * blend_alpha;
        self.fp_weight =
            (self.fp_weight + (target_fp - self.fp_weight) * blend_alpha).clamp(0.0, 1.0);

        if self.blend_progress < 1.0 {
            self.blend_progress =
                (self.blend_progress + (1.0 - self.blend_progress) * blend_alpha).clamp(0.0, 1.0);
            let close = (self.distance - target_distance).abs() < 1e-3
                && (self.fov_degrees - self.target.fov_degrees).abs() < 1e-2
                && (self.fp_weight - target_fp).abs() < 1e-3;
            if self.blend_progress > 0.999 || close {
                self.blend_progress = 1.0;
                self.distance = target_distance;
                self.shoulder_offset = self.target.shoulder_offset;
                self.fov_degrees = self.target.fov_degrees;
                self.hide_head_distance = self.target.hide_head_distance.max(0.0);
                self.bob_amplitude = self.target.bob_amplitude.max(0.0);
                self.bob_frequency = self.target.bob_frequency.max(0.0);
                self.fp_weight = target_fp;
                self.current = self.target;
            }
        }

        // Smoothly enforce active pitch limits when transitioning between presets.
        let [min_p, max_p] = self.active_pitch_limits();
        let clamped_pitch = self.pitch.clamp(min_p, max_p);
        self.pitch += (clamped_pitch - self.pitch) * blend_alpha.max(0.25);

        // 2. Compute camera basis vectors matching OrbitCamera conventions.
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        let back = Vec3::new(sin_yaw * cos_pitch, sin_pitch, cos_yaw * cos_pitch);
        let forward = (-back).normalize_or_zero();
        let right = Vec3::new(cos_yaw, 0.0, -sin_yaw);

        // 3. Resolve pivot and collision pullback along the camera arm.
        let head_anchor = anchor_feet + Vec3::Y * (height * EYE_HEIGHT_RATIO);
        let ray_origin = head_anchor + Vec3::Y * self.shoulder_offset.y;
        let unobstructed_eye = ray_origin + right * self.shoulder_offset.x + back * self.distance;
        let arm_vec = unobstructed_eye - ray_origin;
        let desired_arm_len = arm_vec.length();

        let target_ratio = if desired_arm_len > 1e-5 {
            let ray_dir = arm_vec / desired_arm_len;
            let padding = self.transition.collision_radius.max(0.0);
            let probe_len = desired_arm_len + padding;
            match ray_cast(ray_origin, ray_dir, probe_len) {
                Some(hit_dist) if hit_dist.is_finite() && hit_dist >= 0.0 => {
                    let safe_len = (hit_dist - padding).clamp(0.0, desired_arm_len);
                    (safe_len / desired_arm_len).clamp(0.0, 1.0)
                }
                _ => 1.0,
            }
        } else {
            1.0
        };

        let collision_rate = if target_ratio < self.collision_ratio {
            self.transition.collision_pull_in_speed
        } else {
            self.transition.collision_recover_speed
        };
        let collision_alpha = exp_alpha(collision_rate, dt);
        self.collision_ratio = (self.collision_ratio
            + (target_ratio - self.collision_ratio) * collision_alpha)
            .clamp(0.0, 1.0);

        let actual_arm_len = desired_arm_len * self.collision_ratio;
        self.effective_distance = self.distance * self.collision_ratio;

        // 4. Compute optional walk head-bob / sway (zeroed when reduced_motion is active).
        let bob_offset =
            if self.reduced_motion || self.bob_amplitude <= 1e-6 || self.bob_frequency <= 1e-6 {
                self.bob_blend = 0.0;
                Vec3::ZERO
            } else {
                let active_weight = if on_ground && speed > 0.05 {
                    (speed / 1.5).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let bob_alpha = exp_alpha(10.0, dt);
                self.bob_blend += (active_weight - self.bob_blend) * bob_alpha;
                if active_weight > 0.0 {
                    let pace = (speed / 2.2).clamp(0.5, 1.6);
                    self.bob_phase = (self.bob_phase
                        + dt * self.bob_frequency * std::f32::consts::TAU * pace)
                        % std::f32::consts::TAU;
                }
                let vertical = (self.bob_phase * 2.0).sin() * self.bob_amplitude * self.bob_blend;
                let sway = self.bob_phase.cos() * (self.bob_amplitude * 0.5) * self.bob_blend;
                Vec3::Y * vertical + right * sway
            };

        let eye = if desired_arm_len > 1e-5 {
            ray_origin + (arm_vec / desired_arm_len) * actual_arm_len + bob_offset
        } else {
            ray_origin + bob_offset
        };

        // 5. Build an OrbitCamera whose eye and view direction match exactly even at distance 0.
        let orbit_distance = self.effective_distance.max(MIN_ORBIT_CAMERA_DISTANCE);
        let orbit_pitch = self.pitch.clamp(-ORBIT_POLE_LIMIT, ORBIT_POLE_LIMIT);
        let (o_sin_p, o_cos_p) = orbit_pitch.sin_cos();
        let orbit_back = Vec3::new(sin_yaw * o_cos_p, o_sin_p, cos_yaw * o_cos_p);
        let orbit_forward = -orbit_back;
        let orbit_target = eye + orbit_forward * orbit_distance;

        let camera = OrbitCamera {
            target: orbit_target,
            yaw: self.yaw,
            pitch: orbit_pitch,
            distance: orbit_distance,
            fov_y: self.fov_degrees.to_radians(),
            fit: 0.0,
            ortho_height: None,
        };

        let hide_local_head =
            self.hide_head_distance > 0.0 && actual_arm_len < self.hide_head_distance;

        CameraRigOutput {
            camera,
            eye,
            forward,
            right,
            fov_degrees: self.fov_degrees,
            hide_local_head,
            fp_weight: self.fp_weight,
        }
    }

    fn active_pitch_limits(&self) -> [f32; 2] {
        let low = self.target.pitch_limits[0].min(self.target.pitch_limits[1]);
        let high = self.target.pitch_limits[0].max(self.target.pitch_limits[1]);
        [
            low.clamp(-ORBIT_POLE_LIMIT, ORBIT_POLE_LIMIT),
            high.clamp(-ORBIT_POLE_LIMIT, ORBIT_POLE_LIMIT),
        ]
    }
}

/// Configuration for [`StairSlopeSolver`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TraversalConfig {
    /// Maximum walkable surface incline in degrees (default `45.0`).
    pub max_slope_degrees: f32,
    /// Maximum stair riser height that can be auto-stepped up (default `0.36`).
    pub max_step_height: f32,
    /// Maximum downward snap distance when descending stairs or slopes (default `0.42`).
    pub max_step_down: f32,
    /// Horizontal capsule radius in world units (default `0.32`).
    pub capsule_radius: f32,
    /// Total upright capsule height in world units (default `1.75`).
    pub capsule_height: f32,
    /// Downhill slide acceleration on steep slopes in units/s² (default `14.0`).
    pub slide_gravity: f32,
    /// Vertical tolerance preventing ground-contact chatter on uneven surfaces (default `0.04`).
    pub ground_snap_hysteresis: f32,
}

impl Default for TraversalConfig {
    fn default() -> Self {
        Self {
            max_slope_degrees: 45.0,
            max_step_height: 0.36,
            max_step_down: 0.42,
            capsule_radius: 0.32, // design-lint: 3D character physics capsule radius in meters.
            capsule_height: 1.75,
            slide_gravity: 14.0,
            ground_snap_hysteresis: 0.04,
        }
    }
}

/// Surface hit returned by downward ground probing during traversal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundContact {
    /// World-space contact point on the supporting surface.
    pub point: Vec3,
    /// Upward-facing surface normal at [`Self::point`].
    pub normal: Vec3,
    /// Downward distance from the probe origin to [`Self::point`].
    pub distance: f32,
}

/// Resolved kinematic step produced by [`StairSlopeSolver`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraversalResult {
    /// Resolved feet position after traversal.
    pub position: Vec3,
    /// Resolved character velocity (with `y == 0.0` when grounded on walkable terrain).
    pub velocity: Vec3,
    /// Whether the character stands on walkable ground (`angle <= max_slope_degrees`).
    pub on_ground: bool,
    /// Whether the character is sliding on a slope steeper than `max_slope_degrees`.
    pub on_steep_slope: bool,
    /// Positive vertical height climbed via stair auto-step-up on this step.
    pub stepped_up: f32,
    /// Positive vertical drop absorbed via stair/ramp step-down ground snap on this step.
    pub stepped_down: f32,
    /// Surface normal of the contacted ground or steep slope (`Vec3::Y` when airborne).
    pub ground_normal: Vec3,
    /// Surface slope incline angle in degrees (`0.0` when flat or airborne).
    pub slope_angle_deg: f32,
}

/// World-query interface used by [`StairSlopeSolver::solve_step_with_probe`].
pub trait SurfaceProbe {
    /// Casts downward (`-Y`) from `origin` up to `max_distance` and returns the highest hit.
    fn probe_ground(&self, origin: Vec3, max_distance: f32) -> Option<GroundContact>;

    /// Returns `true` if a capsule at `feet` with `radius` and `height` intersects geometry.
    fn probe_blocked(&self, feet: Vec3, radius: f32, height: f32) -> bool;
}

/// Kinematic stair, ramp, and steep-slope traversal solver.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StairSlopeSolver {
    /// Traversal tolerances and capsule dimensions.
    pub config: TraversalConfig,
}

impl StairSlopeSolver {
    /// Creates a new solver with the given [`TraversalConfig`].
    pub const fn new(config: TraversalConfig) -> Self {
        Self { config }
    }

    /// Solves one traversal step using a [`SurfaceProbe`] implementation.
    pub fn solve_step_with_probe(
        &self,
        pos: Vec3,
        desired_horiz_disp: Vec3,
        vertical_vel: f32,
        was_grounded: bool,
        dt: f32,
        probe: &impl SurfaceProbe,
    ) -> TraversalResult {
        self.solve_step(
            pos,
            desired_horiz_disp,
            vertical_vel,
            was_grounded,
            dt,
            |origin, max_dist| probe.probe_ground(origin, max_dist),
            |feet, radius, height| probe.probe_blocked(feet, radius, height),
        )
    }

    /// Resolves one kinematic traversal tick over flat ground, slopes, stairs, and steep cliffs.
    ///
    /// - `probe_ground(origin, max_dist)` probes downward (`-Y`) from `origin` up to `max_dist`.
    /// - `probe_blocked(feet, radius, height)` checks whether a capsule at `feet` is obstructed.
    #[allow(clippy::too_many_arguments)]
    pub fn solve_step(
        &self,
        pos: Vec3,
        desired_horiz_disp: Vec3,
        vertical_vel: f32,
        was_grounded: bool,
        dt: f32,
        mut probe_ground: impl FnMut(Vec3, f32) -> Option<GroundContact>,
        mut probe_blocked: impl FnMut(Vec3, f32, f32) -> bool,
    ) -> TraversalResult {
        if !dt.is_finite() || dt <= 0.0 {
            return TraversalResult {
                position: pos,
                velocity: Vec3::new(0.0, vertical_vel, 0.0),
                on_ground: was_grounded,
                on_steep_slope: false,
                stepped_up: 0.0,
                stepped_down: 0.0,
                ground_normal: Vec3::Y,
                slope_angle_deg: 0.0,
            };
        }

        let cfg = self.config;
        let radius = cfg.capsule_radius.max(0.01);
        let height = cfg.capsule_height.max(radius * 2.0);
        let lift = cfg.ground_snap_hysteresis.max(0.02);
        let horiz = desired_horiz_disp.with_y(0.0);
        let horiz_len = horiz.length();

        // Jumping / rising upward leaves ground contact immediately.
        if vertical_vel > 0.0 {
            let mut next_pos = pos;
            if horiz_len > 1e-6 && !probe_blocked(pos + horiz, radius, height) {
                next_pos += horiz;
            }
            let rose = next_pos + Vec3::Y * (vertical_vel * dt);
            let (final_pos, final_vy) = if !probe_blocked(rose, radius, height) {
                (rose, vertical_vel)
            } else {
                (next_pos, 0.0)
            };
            return TraversalResult {
                position: final_pos,
                velocity: Vec3::new(
                    (final_pos.x - pos.x) / dt,
                    final_vy,
                    (final_pos.z - pos.z) / dt,
                ),
                on_ground: false,
                on_steep_slope: false,
                stepped_up: 0.0,
                stepped_down: 0.0,
                ground_normal: Vec3::Y,
                slope_angle_deg: 0.0,
            };
        }

        // Probe the surface directly beneath the current feet position.
        let current_contact = probe_ground(
            pos + Vec3::Y * lift,
            lift + cfg.ground_snap_hysteresis * 2.0,
        )
        .filter(|c| {
            c.distance >= 0.0
                && (c.point.y - pos.y).abs() <= cfg.ground_snap_hysteresis * 2.0 + lift
        });

        // Case 1: Standing on a steep slope -> block uphill entry and slide downhill.
        if let Some(contact) = current_contact {
            let (normal, angle) = normalized_surface(contact.normal);
            if !self.is_walkable(normal, angle) && normal.y > 0.05 {
                return self.solve_steep_slide(
                    pos,
                    horiz,
                    vertical_vel,
                    dt,
                    normal,
                    angle,
                    radius,
                    height,
                    &mut probe_ground,
                    &mut probe_blocked,
                );
            }
        }

        // Case 2: Airborne descent (was_grounded == false and no current ground support).
        if !was_grounded && current_contact.is_none() {
            let mut candidate = pos;
            if horiz_len > 1e-6 && !probe_blocked(pos + horiz, radius, height) {
                candidate += horiz;
            }
            let fall_y = candidate.y + vertical_vel * dt;
            let drop_dist = (candidate.y - fall_y).max(0.0);
            let landing = probe_ground(
                candidate + Vec3::Y * lift,
                lift + drop_dist + cfg.ground_snap_hysteresis,
            );
            if let Some(hit) = landing {
                if hit.distance >= 0.0
                    && hit.point.y >= fall_y - cfg.ground_snap_hysteresis
                    && hit.point.y <= candidate.y + lift
                {
                    let (normal, angle) = normalized_surface(hit.normal);
                    let landed_pos = candidate.with_y(hit.point.y);
                    if self.is_walkable(normal, angle) {
                        return TraversalResult {
                            position: landed_pos,
                            velocity: Vec3::new(
                                (landed_pos.x - pos.x) / dt,
                                0.0,
                                (landed_pos.z - pos.z) / dt,
                            ),
                            on_ground: true,
                            on_steep_slope: false,
                            stepped_up: 0.0,
                            stepped_down: 0.0,
                            ground_normal: normal,
                            slope_angle_deg: angle,
                        };
                    }
                    if normal.y > 0.05 {
                        return self.solve_steep_slide(
                            landed_pos,
                            Vec3::ZERO,
                            vertical_vel,
                            dt,
                            normal,
                            angle,
                            radius,
                            height,
                            &mut probe_ground,
                            &mut probe_blocked,
                        );
                    }
                }
            }
            let air_pos = candidate.with_y(fall_y);
            return TraversalResult {
                position: air_pos,
                velocity: Vec3::new(
                    (air_pos.x - pos.x) / dt,
                    vertical_vel,
                    (air_pos.z - pos.z) / dt,
                ),
                on_ground: false,
                on_steep_slope: false,
                stepped_up: 0.0,
                stepped_down: 0.0,
                ground_normal: Vec3::Y,
                slope_angle_deg: 0.0,
            };
        }

        // Case 3: Grounded traversal on flat ground, ramps, and stairs.
        let (base_normal, base_angle) = current_contact
            .map(|c| normalized_surface(c.normal))
            .unwrap_or((Vec3::Y, 0.0));

        // 3a. Project horizontal displacement onto the current walkable slope tangent plane.
        let projected_disp = if horiz_len > 1e-6 && base_normal.y > 1e-4 {
            let slope_y = -(base_normal.x * horiz.x + base_normal.z * horiz.z) / base_normal.y;
            Vec3::new(horiz.x, slope_y, horiz.z).normalize_or_zero() * horiz_len
        } else {
            Vec3::ZERO
        };

        let candidate = pos + projected_disp;

        // 3b. If base candidate is blocked, attempt stair auto-step-up.
        if horiz_len > 1e-6 && probe_blocked(candidate, radius, height) {
            let lifted = Vec3::new(candidate.x, pos.y + cfg.max_step_height, candidate.z);
            if !probe_blocked(lifted, radius, height) {
                if let Some(tread) = probe_ground(
                    lifted + Vec3::Y * 0.01,
                    cfg.max_step_height + cfg.ground_snap_hysteresis + 0.01,
                ) {
                    let (tread_normal, tread_angle) = normalized_surface(tread.normal);
                    let rise = tread.point.y - pos.y;
                    if tread.distance >= 0.0
                        && rise > 0.0
                        && rise <= cfg.max_step_height + 1e-4
                        && self.is_walkable(tread_normal, tread_angle)
                    {
                        let stepped_pos = Vec3::new(candidate.x, tread.point.y, candidate.z);
                        if !probe_blocked(stepped_pos, radius, height) {
                            return TraversalResult {
                                position: stepped_pos,
                                velocity: Vec3::new(
                                    (stepped_pos.x - pos.x) / dt,
                                    0.0,
                                    (stepped_pos.z - pos.z) / dt,
                                ),
                                on_ground: true,
                                on_steep_slope: false,
                                stepped_up: rise,
                                stepped_down: 0.0,
                                ground_normal: tread_normal,
                                slope_angle_deg: tread_angle,
                            };
                        }
                    }
                }
            }

            // Obstacle too tall, ceiling too low, or steep wall: stay at current horizontal pos.
            return TraversalResult {
                position: pos,
                velocity: Vec3::ZERO,
                on_ground: current_contact.is_some() || was_grounded,
                on_steep_slope: false,
                stepped_up: 0.0,
                stepped_down: 0.0,
                ground_normal: base_normal,
                slope_angle_deg: base_angle,
            };
        }

        // 3c. Base movement succeeded; resolve ground contact, gentle rises, and step-down snap.
        let probe_up = cfg.max_step_height.max(lift);
        let probe_origin = candidate + Vec3::Y * probe_up;
        let max_probe_dist = probe_up + cfg.max_step_down;

        if let Some(hit) = probe_ground(probe_origin, max_probe_dist) {
            if hit.distance >= 0.0 {
                let (hit_normal, hit_angle) = normalized_surface(hit.normal);
                let rise_from_pos = hit.point.y - pos.y;
                let drop_from_pos = pos.y - hit.point.y;

                // Reject an unsteppable cliff higher than max_step_height.
                if rise_from_pos > cfg.max_step_height + 1e-4 {
                    return TraversalResult {
                        position: pos,
                        velocity: Vec3::ZERO,
                        on_ground: true,
                        on_steep_slope: false,
                        stepped_up: 0.0,
                        stepped_down: 0.0,
                        ground_normal: base_normal,
                        slope_angle_deg: base_angle,
                    };
                }

                // Walkable surface within step-up / step-down range.
                if self.is_walkable(hit_normal, hit_angle)
                    && drop_from_pos <= cfg.max_step_down + 1e-4
                {
                    let snapped = candidate.with_y(hit.point.y);
                    // Report stepped_up only when vertical rise exceeds smooth slope projection.
                    let extra_rise = hit.point.y - candidate.y;
                    let stepped_up =
                        if extra_rise > cfg.ground_snap_hysteresis && rise_from_pos > 0.0 {
                            rise_from_pos
                        } else {
                            0.0
                        };
                    // Report stepped_down when snapping down below the tangent-projected height.
                    let extra_drop = candidate.y - hit.point.y;
                    let stepped_down = if extra_drop > 1e-4 && drop_from_pos > 0.0 {
                        extra_drop
                    } else {
                        0.0
                    };
                    return TraversalResult {
                        position: snapped,
                        velocity: Vec3::new(
                            (snapped.x - pos.x) / dt,
                            0.0,
                            (snapped.z - pos.z) / dt,
                        ),
                        on_ground: true,
                        on_steep_slope: false,
                        stepped_up,
                        stepped_down,
                        ground_normal: hit_normal,
                        slope_angle_deg: hit_angle,
                    };
                }

                // Steep slope ahead: block uphill climb; slide if descending onto it.
                if !self.is_walkable(hit_normal, hit_angle) {
                    if rise_from_pos > 1e-4 {
                        return TraversalResult {
                            position: pos,
                            velocity: Vec3::ZERO,
                            on_ground: true,
                            on_steep_slope: false,
                            stepped_up: 0.0,
                            stepped_down: 0.0,
                            ground_normal: base_normal,
                            slope_angle_deg: base_angle,
                        };
                    }
                    if drop_from_pos <= cfg.max_step_down + 1e-4 && hit_normal.y > 0.05 {
                        let on_steep = candidate.with_y(hit.point.y);
                        return self.solve_steep_slide(
                            on_steep,
                            Vec3::ZERO,
                            vertical_vel,
                            dt,
                            hit_normal,
                            hit_angle,
                            radius,
                            height,
                            &mut probe_ground,
                            &mut probe_blocked,
                        );
                    }
                }
            }
        }

        // 3d. Stepped off a ledge deeper than max_step_down -> become airborne without bouncing.
        let airborne_pos = candidate.with_y(pos.y + vertical_vel * dt);
        TraversalResult {
            position: airborne_pos,
            velocity: Vec3::new(
                (airborne_pos.x - pos.x) / dt,
                vertical_vel,
                (airborne_pos.z - pos.z) / dt,
            ),
            on_ground: false,
            on_steep_slope: false,
            stepped_up: 0.0,
            stepped_down: 0.0,
            ground_normal: Vec3::Y,
            slope_angle_deg: 0.0,
        }
    }

    #[inline]
    fn is_walkable(&self, normal: Vec3, angle_deg: f32) -> bool {
        normal.y > 0.0 && angle_deg <= self.config.max_slope_degrees + 1e-3
    }

    #[allow(clippy::too_many_arguments)]
    fn solve_steep_slide(
        &self,
        pos: Vec3,
        mut horiz: Vec3,
        vertical_vel: f32,
        dt: f32,
        normal: Vec3,
        angle_deg: f32,
        radius: f32,
        height: f32,
        probe_ground: &mut impl FnMut(Vec3, f32) -> Option<GroundContact>,
        probe_blocked: &mut impl FnMut(Vec3, f32, f32) -> bool,
    ) -> TraversalResult {
        let cfg = self.config;
        let horiz_down = Vec3::new(normal.x, 0.0, normal.z).normalize_or_zero();

        // Block any uphill component pushing into the steep incline.
        let into_slope = horiz.dot(horiz_down);
        if into_slope < 0.0 {
            horiz -= horiz_down * into_slope;
        }

        // Downhill tangent vector lying in the slope plane.
        let down_tangent = (normal * normal.y - Vec3::Y).normalize_or_zero();
        let sin_theta = (1.0 - normal.y * normal.y).max(0.0).sqrt();

        // Accumulate downhill speed from prior vertical velocity + slide gravity.
        let prev_slide_speed = if sin_theta > 1e-3 {
            (-vertical_vel / sin_theta).max(0.0)
        } else {
            0.0
        };
        let slide_speed = prev_slide_speed + cfg.slide_gravity.max(0.0) * sin_theta * dt;
        let slide_vel = down_tangent * slide_speed;

        // Project allowed lateral/downhill horizontal control onto the slope plane.
        let lateral_disp = if horiz.length_squared() > 1e-10 {
            let slope_y = -(normal.x * horiz.x + normal.z * horiz.z) / normal.y.max(0.05);
            Vec3::new(horiz.x, slope_y, horiz.z).normalize_or_zero() * horiz.length()
        } else {
            Vec3::ZERO
        };

        let total_disp = lateral_disp + slide_vel * dt;
        let candidate = pos + total_disp;
        let next_pos = if !probe_blocked(candidate, radius, height) {
            candidate
        } else {
            pos
        };

        // Check whether sliding reached walkable ground at the base of the cliff.
        let lift = cfg.ground_snap_hysteresis.max(0.02);
        if let Some(hit) = probe_ground(next_pos + Vec3::Y * lift, lift + cfg.max_step_down) {
            if hit.distance >= 0.0 && (next_pos.y - hit.point.y).abs() <= cfg.max_step_down {
                let (hit_normal, hit_angle) = normalized_surface(hit.normal);
                let snapped = next_pos.with_y(hit.point.y);
                if self.is_walkable(hit_normal, hit_angle) {
                    return TraversalResult {
                        position: snapped,
                        velocity: Vec3::new(
                            (snapped.x - pos.x) / dt,
                            0.0,
                            (snapped.z - pos.z) / dt,
                        ),
                        on_ground: true,
                        on_steep_slope: false,
                        stepped_up: 0.0,
                        stepped_down: (pos.y - snapped.y).max(0.0),
                        ground_normal: hit_normal,
                        slope_angle_deg: hit_angle,
                    };
                }
                return TraversalResult {
                    position: snapped,
                    velocity: slide_vel + lateral_disp / dt,
                    on_ground: false,
                    on_steep_slope: true,
                    stepped_up: 0.0,
                    stepped_down: 0.0,
                    ground_normal: hit_normal,
                    slope_angle_deg: hit_angle,
                };
            }
        }

        TraversalResult {
            position: next_pos,
            velocity: slide_vel + lateral_disp / dt,
            on_ground: false,
            on_steep_slope: true,
            stepped_up: 0.0,
            stepped_down: 0.0,
            ground_normal: normal,
            slope_angle_deg: angle_deg,
        }
    }
}

/// Normalizes a surface normal and returns `(unit_normal, slope_angle_deg)`.
#[inline]
fn normalized_surface(normal: Vec3) -> (Vec3, f32) {
    let n = normal.normalize_or_zero();
    let unit = if n.length_squared() > 1e-6 {
        n
    } else {
        Vec3::Y
    };
    (unit, slope_angle_degrees(unit))
}

/// World-space object that can be focused and triggered by [`InteractionScanner`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Interactable {
    /// Stable unique identifier for the interactable.
    pub id: u64,
    /// Display name of the object (e.g. `"Oak Door"`, `"Merchant"`).
    pub label: String,
    /// Action verb presented in the prompt (e.g. `"Open"`, `"Talk"`, `"Climb"`).
    pub verb: String,
    /// World-space anchor position for distance, cone, and line-of-sight tests.
    pub position: Vec3,
    /// Maximum interaction distance from the camera eye.
    pub max_range: f32,
    /// Minimum dot product between look direction and direction to target (`-1.0..=1.0`).
    pub cone_cos: f32,
    /// Seconds the interact button must be held (`0.0` for instant tap activation).
    pub hold_seconds: f32,
    /// Priority tie-breaker (higher values are preferred when multiple targets overlap).
    pub priority: i32,
    /// Whether this interactable is currently active and focusable.
    pub enabled: bool,
}

/// Resolved UI-ready interaction prompt emitted by [`InteractionScanner::scan`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InteractionPrompt {
    /// Identifier of the focused [`Interactable`].
    pub target_id: u64,
    /// Action verb to display (e.g. `"Open"`).
    pub verb: String,
    /// Object label to display (e.g. `"Chest"`).
    pub label: String,
    /// World-space position for anchoring an in-world prompt indicator.
    pub world_position: Vec3,
    /// Distance from the camera eye to [`Self::world_position`].
    pub distance: f32,
    /// Hold progress in `0.0..=1.0` (`1.0` on activation).
    pub hold_progress: f32,
    /// `true` on the exact frame the interaction completes / triggers.
    pub triggered: bool,
    /// Composite focus score used to rank this candidate.
    pub focus_score: f32,
}

/// Focus scanner with sticky hysteresis and tap/hold interaction tracking.
#[derive(Clone, Debug)]
pub struct InteractionScanner {
    focused_id: Option<u64>,
    hold_elapsed: f32,
    hold_fired: bool,
    hysteresis_bonus: f32,
}

impl Default for InteractionScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl InteractionScanner {
    /// Creates a scanner with the default sticky hysteresis bonus (`0.12`).
    pub const fn new() -> Self {
        Self {
            focused_id: None,
            hold_elapsed: 0.0,
            hold_fired: false,
            hysteresis_bonus: DEFAULT_HYSTERESIS_BONUS,
        }
    }

    /// Creates a scanner with a custom sticky hysteresis bonus.
    pub const fn with_hysteresis(hysteresis_bonus: f32) -> Self {
        Self {
            focused_id: None,
            hold_elapsed: 0.0,
            hold_fired: false,
            hysteresis_bonus: if hysteresis_bonus > 0.0 {
                hysteresis_bonus
            } else {
                0.0
            },
        }
    }

    /// Returns the currently focused interactable ID, if any.
    pub const fn focused_id(&self) -> Option<u64> {
        self.focused_id
    }

    /// Clears current focus and hold progress.
    pub fn reset(&mut self) {
        self.focused_id = None;
        self.hold_elapsed = 0.0;
        self.hold_fired = false;
    }

    /// Scans `interactables` from `eye` looking along `look_dir` and updates tap/hold state.
    ///
    /// `has_los(eye, target_pos)` should return `true` when line-of-sight is unobstructed.
    #[allow(clippy::too_many_arguments)]
    pub fn scan(
        &mut self,
        eye: Vec3,
        look_dir: Vec3,
        interactables: &[Interactable],
        interact_pressed: bool,
        interact_held: bool,
        dt: f32,
        mut has_los: impl FnMut(Vec3, Vec3) -> bool,
    ) -> Option<InteractionPrompt> {
        let look = look_dir.normalize_or_zero();
        if look.length_squared() < 1e-6 {
            self.reset();
            return None;
        }

        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        let mut best: Option<(&Interactable, f32, f32)> = None;

        for item in interactables {
            if !item.enabled || !item.max_range.is_finite() || item.max_range <= 0.0 {
                continue;
            }
            let to_item = item.position - eye;
            let distance = to_item.length();
            if !distance.is_finite() || distance > item.max_range {
                continue;
            }
            let view_dot = if distance > 1e-6 {
                (to_item / distance).dot(look)
            } else {
                1.0
            };

            let is_focused = self.focused_id == Some(item.id);
            let cone_span = (1.0 - item.cone_cos).max(1e-4);
            let min_cone = if is_focused {
                (item.cone_cos - cone_span * self.hysteresis_bonus).max(-1.0)
            } else {
                item.cone_cos
            };
            if view_dot < min_cone {
                continue;
            }
            if !has_los(eye, item.position) {
                continue;
            }

            let angle_score = (view_dot - item.cone_cos) / cone_span;
            let range_score = 1.0 - (distance / item.max_range).clamp(0.0, 1.0);
            let priority_score = item.priority as f32 * 0.5;
            let sticky_bonus = if is_focused {
                self.hysteresis_bonus
            } else {
                0.0
            };
            let focus_score = angle_score + range_score * 0.35 + priority_score + sticky_bonus;

            let replaces = match best {
                None => true,
                Some((prev, prev_dist, prev_score)) => {
                    if (focus_score - prev_score).abs() > 1e-5 {
                        focus_score > prev_score
                    } else if (distance - prev_dist).abs() > 1e-5 {
                        distance < prev_dist
                    } else {
                        item.id < prev.id
                    }
                }
            };
            if replaces {
                best = Some((item, distance, focus_score));
            }
        }

        let Some((target, distance, focus_score)) = best else {
            self.reset();
            return None;
        };

        if self.focused_id != Some(target.id) {
            self.focused_id = Some(target.id);
            self.hold_elapsed = 0.0;
            self.hold_fired = false;
        }

        let (hold_progress, triggered) = if target.hold_seconds <= 0.0 {
            let trig = interact_pressed;
            (if trig { 1.0 } else { 0.0 }, trig)
        } else if !interact_held && !interact_pressed {
            self.hold_elapsed = 0.0;
            self.hold_fired = false;
            (0.0, false)
        } else if self.hold_fired {
            (1.0, false)
        } else {
            self.hold_elapsed += dt;
            let progress = (self.hold_elapsed / target.hold_seconds).clamp(0.0, 1.0);
            if self.hold_elapsed >= target.hold_seconds {
                self.hold_fired = true;
                (1.0, true)
            } else {
                (progress, false)
            }
        };

        Some(InteractionPrompt {
            target_id: target.id,
            verb: target.verb.clone(),
            label: target.label.clone(),
            world_position: target.position,
            distance,
            hold_progress,
            triggered,
            focus_score,
        })
    }
}

/// Camera-relative locomotion and viewmodel animation layer weights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CameraRelativeLayers {
    /// Forward/backpedal locomotion blend weight in `-1.0..=1.0` relative to facing.
    pub forward_weight: f32,
    /// Right/left strafe locomotion blend weight in `-1.0..=1.0` relative to facing.
    pub strafe_weight: f32,
    /// Clamped upper-body aim pitch in radians (positive aims upward).
    pub upper_body_aim_pitch: f32,
    /// Clamped relative yaw between camera look direction and pelvis facing in radians.
    pub upper_body_aim_yaw: f32,
    /// First-person camera-locked viewmodel layer weight (`0.0..=1.0`).
    pub fp_viewmodel_weight: f32,
    /// Third-person full-body mesh/animation visibility weight (`0.0..=1.0`).
    pub tp_fullbody_weight: f32,
    /// Whether the character's head bone/mesh should be hidden locally.
    pub hide_head_bone: bool,
}

impl CameraRelativeLayers {
    /// Computes animation layer weights from the current camera rig, pelvis yaw, and velocity.
    ///
    /// `character_yaw` follows `Play`'s facing convention where yaw `0.0` faces `+Z`
    /// (`forward = (sin(yaw), 0, cos(yaw))`).
    pub fn compute(
        camera: &CameraRigOutput,
        character_yaw: f32,
        world_velocity: Vec3,
        max_speed: f32,
    ) -> Self {
        let (sin_c, cos_c) = character_yaw.sin_cos();
        let char_forward = Vec3::new(sin_c, 0.0, cos_c);
        // Right-handed Y-up: forward x Y gives the character's right vector.
        let char_right = char_forward.cross(Vec3::Y);

        let (forward_weight, strafe_weight) = if max_speed.is_finite() && max_speed > 1e-6 {
            let horiz_vel = world_velocity.with_y(0.0);
            (
                (horiz_vel.dot(char_forward) / max_speed).clamp(-1.0, 1.0),
                (horiz_vel.dot(char_right) / max_speed).clamp(-1.0, 1.0),
            )
        } else {
            (0.0, 0.0)
        };

        let cam_fwd = camera.forward.normalize_or_zero();
        let upper_body_aim_pitch = if cam_fwd.length_squared() > 1e-6 {
            cam_fwd
                .y
                .clamp(-1.0, 1.0)
                .asin()
                .clamp(-MAX_AIM_PITCH, MAX_AIM_PITCH)
        } else {
            0.0
        };

        let cam_horiz = cam_fwd.with_y(0.0);
        let upper_body_aim_yaw = if cam_horiz.length_squared() > 1e-6 {
            let cam_yaw = cam_horiz.x.atan2(cam_horiz.z);
            wrap_angle(cam_yaw - character_yaw).clamp(-MAX_AIM_YAW, MAX_AIM_YAW)
        } else {
            0.0
        };

        let fp_viewmodel_weight = camera.fp_weight.clamp(0.0, 1.0);
        let tp_fullbody_weight = (1.0 - fp_viewmodel_weight).clamp(0.0, 1.0);

        Self {
            forward_weight,
            strafe_weight,
            upper_body_aim_pitch,
            upper_body_aim_yaw,
            fp_viewmodel_weight,
            tp_fullbody_weight,
            hide_head_bone: camera.hide_local_head,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perspective_preset_defaults_and_cycle_order() {
        let mut cam = PresentationCamera::new(PerspectivePreset::third_person());
        assert_eq!(cam.mode(), PerspectiveMode::ThirdPerson);
        assert!(!cam.body_follows_camera_yaw());

        cam.cycle_mode();
        assert_eq!(cam.mode(), PerspectiveMode::OverShoulder);
        assert!(cam.body_follows_camera_yaw());

        cam.cycle_mode();
        assert_eq!(cam.mode(), PerspectiveMode::FirstPerson);
        assert!(cam.body_follows_camera_yaw());

        cam.cycle_mode();
        assert_eq!(cam.mode(), PerspectiveMode::ThirdPerson);

        cam.set_mode(PerspectivePreset::cutscene());
        assert_eq!(cam.mode(), PerspectiveMode::Cutscene);
        cam.cycle_mode();
        assert_eq!(cam.mode(), PerspectiveMode::ThirdPerson);
    }

    #[test]
    fn first_person_orbit_camera_matches_exact_eye_and_forward() {
        let mut cam = PresentationCamera::new(PerspectivePreset::first_person());
        cam.apply_look(0.45, -0.3);
        let out = cam.update(
            1.0 / 60.0,
            Vec3::new(2.0, 1.0, -3.0),
            1.8,
            0.0,
            true,
            |_, _, _| None,
        );

        assert!(out.hide_local_head);
        assert!((out.fp_weight - 1.0).abs() < 1e-5);
        assert!(out.camera.eye().distance(out.eye) < 1e-4);
        let cam_fwd = (out.camera.target - out.camera.eye()).normalize();
        assert!(cam_fwd.distance(out.forward) < 1e-4);
        assert!((out.fov_degrees - 72.0).abs() < 1e-4);
        assert!((out.camera.fov_y - 72.0_f32.to_radians()).abs() < 1e-4);
    }

    #[test]
    fn smooth_transition_between_third_person_and_first_person() {
        let mut cam = PresentationCamera::new(PerspectivePreset::third_person());
        let start = cam.update(1.0 / 60.0, Vec3::ZERO, 1.75, 0.0, true, |_, _, _| None);
        assert!((start.fp_weight - 0.0).abs() < 1e-5);
        assert!(!start.hide_local_head);

        cam.set_mode(PerspectivePreset::first_person());
        let mid = cam.update(0.05, Vec3::ZERO, 1.75, 0.0, true, |_, _, _| None);
        assert!(mid.fp_weight > 0.1 && mid.fp_weight < 0.9);
        assert!(mid.fov_degrees > 55.0 && mid.fov_degrees < 72.0);
        assert!(cam.effective_distance() > 0.1 && cam.effective_distance() < 2.8);

        let mut final_out = mid;
        for _ in 0..120 {
            final_out = cam.update(1.0 / 60.0, Vec3::ZERO, 1.75, 0.0, true, |_, _, _| None);
        }
        assert!((final_out.fp_weight - 1.0).abs() < 1e-3);
        assert!((final_out.fov_degrees - 72.0).abs() < 1e-2);
        assert!(final_out.hide_local_head);
        assert!((cam.blend_progress() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn wall_collision_pulls_in_fast_and_recovers_smoothly() {
        let mut cam = PresentationCamera::new(PerspectivePreset::third_person());
        let open = cam.update(1.0 / 60.0, Vec3::ZERO, 1.75, 0.0, true, |_, _, _| None);
        assert!((cam.effective_distance() - 2.8).abs() < 1e-4);
        assert!(!open.hide_local_head);

        // Wall suddenly appears at 1.0m along the camera arm.
        for _ in 0..15 {
            cam.update(1.0 / 60.0, Vec3::ZERO, 1.75, 0.0, true, |_, _, max_d| {
                (max_d >= 1.0).then_some(1.0)
            });
        }
        let pulled_in = cam.effective_distance();
        assert!(
            pulled_in < 0.95,
            "expected fast pull-in near 1.0 - collision_radius, got {pulled_in}"
        );

        // Wall very close hides local head mesh even in third-person.
        let mut close_out = open;
        for _ in 0..30 {
            close_out = cam.update(1.0 / 60.0, Vec3::ZERO, 1.75, 0.0, true, |_, _, max_d| {
                (max_d >= 0.30).then_some(0.30)
            });
        }
        assert!(close_out.hide_local_head);

        // Wall disappears: camera recovers smoothly rather than snapping in one frame.
        let before_recover = cam.effective_distance();
        cam.update(1.0 / 60.0, Vec3::ZERO, 1.75, 0.0, true, |_, _, _| None);
        let after_one_frame = cam.effective_distance();
        assert!(after_one_frame > before_recover);
        assert!(after_one_frame < 2.0);

        for _ in 0..120 {
            cam.update(1.0 / 60.0, Vec3::ZERO, 1.75, 0.0, true, |_, _, _| None);
        }
        assert!((cam.effective_distance() - 2.8).abs() < 0.05);
    }

    #[test]
    fn reduced_motion_zeroes_head_bob() {
        let mut normal_cam = PresentationCamera::new(PerspectivePreset::first_person());
        let mut reduced_cam = PresentationCamera::new(PerspectivePreset::first_person());
        reduced_cam.set_reduced_motion(true);

        let anchor = Vec3::new(0.0, 0.0, 0.0);
        let mut max_normal_delta = 0.0_f32;
        let mut max_reduced_delta = 0.0_f32;
        let base_y = 1.75 * EYE_HEIGHT_RATIO;

        for _ in 0..60 {
            let n = normal_cam.update(1.0 / 60.0, anchor, 1.75, 3.0, true, |_, _, _| None);
            let r = reduced_cam.update(1.0 / 60.0, anchor, 1.75, 3.0, true, |_, _, _| None);
            max_normal_delta = max_normal_delta.max((n.eye.y - base_y).abs());
            max_reduced_delta = max_reduced_delta.max((r.eye.y - base_y).abs());
        }

        assert!(max_normal_delta > 0.01);
        assert!(max_reduced_delta < 1e-6);
    }

    #[test]
    fn pitch_limits_are_clamped_per_preset() {
        let mut cam = PresentationCamera::new(PerspectivePreset::third_person());
        cam.apply_look(0.0, 5.0);
        assert!((cam.pitch() - 1.25).abs() < 1e-5);
        cam.apply_look(0.0, -5.0);
        assert!((cam.pitch() + 0.85).abs() < 1e-5);

        cam.set_mode(PerspectivePreset::first_person());
        cam.apply_look(0.0, -5.0);
        assert!((cam.pitch() + 1.42).abs() < 1e-5);
    }

    #[test]
    fn stair_solver_climbs_walkable_slope_without_speed_loss() {
        let solver = StairSlopeSolver::default();
        let angle = 30.0_f32.to_radians();
        let slope_tan = angle.tan();
        let normal = Vec3::new(-angle.sin(), angle.cos(), 0.0).normalize();

        let probe_ground = |origin: Vec3, max_dist: f32| {
            let y = origin.x.max(0.0) * slope_tan;
            let dist = origin.y - y;
            (dist >= 0.0 && dist <= max_dist).then_some(GroundContact {
                point: Vec3::new(origin.x, y, origin.z),
                normal,
                distance: dist,
            })
        };

        let mut pos = Vec3::new(0.5, 0.5 * slope_tan, 0.0);
        let disp = Vec3::new(0.1, 0.0, 0.0);
        let dt = 1.0 / 60.0;
        let res = solver.solve_step(pos, disp, 0.0, true, dt, probe_ground, |_, _, _| false);

        assert!(res.on_ground);
        assert!(!res.on_steep_slope);
        assert!((res.slope_angle_deg - 30.0).abs() < 0.2);
        assert_eq!(res.velocity.y, 0.0);
        // 3D displacement length along the 30-degree ramp matches desired horizontal length.
        assert!((res.position.distance(pos) - 0.1).abs() < 1e-3);
        pos = res.position;
        assert!((pos.y - pos.x * slope_tan).abs() < 1e-4);
    }

    #[test]
    fn stair_solver_blocks_steep_slope_climb_and_slides_downhill() {
        let solver = StairSlopeSolver::default();
        let angle = 60.0_f32.to_radians();
        let slope_tan = angle.tan();
        // Slope rises along +X, so downhill is -X.
        let normal = Vec3::new(-angle.sin(), angle.cos(), 0.0).normalize();

        let probe_ground = |origin: Vec3, max_dist: f32| {
            let y = origin.x * slope_tan;
            let dist = origin.y - y;
            (dist >= 0.0 && dist <= max_dist).then_some(GroundContact {
                point: Vec3::new(origin.x, y, origin.z),
                normal,
                distance: dist,
            })
        };

        let start = Vec3::new(2.0, 2.0 * slope_tan, 0.0);
        // Try to move uphill (+X).
        let res = solver.solve_step(
            start,
            Vec3::new(0.15, 0.0, 0.0),
            0.0,
            false,
            0.05,
            probe_ground,
            |_, _, _| false,
        );

        assert!(!res.on_ground);
        assert!(res.on_steep_slope);
        assert!((res.slope_angle_deg - 60.0).abs() < 0.2);
        assert!(
            res.position.x < start.x && res.position.y < start.y,
            "expected downhill slide, got start={start:?} end={:?}",
            res.position
        );
        assert!(res.velocity.x < 0.0 && res.velocity.y < 0.0);
    }

    #[test]
    fn stair_solver_steps_up_riser_and_blocks_tall_wall() {
        let solver = StairSlopeSolver::default();
        let step_h = 0.28;

        // Stair riser at x >= 1.0 of height 0.28 (<= max_step_height 0.36).
        let probe_ground = |origin: Vec3, max_dist: f32| {
            let y = if origin.x >= 1.0 { step_h } else { 0.0 };
            let dist = origin.y - y;
            (dist >= 0.0 && dist <= max_dist).then_some(GroundContact {
                point: Vec3::new(origin.x, y, origin.z),
                normal: Vec3::Y,
                distance: dist,
            })
        };
        let probe_blocked = |feet: Vec3, _r: f32, _h: f32| feet.x >= 1.0 && feet.y < step_h - 1e-4;

        let res = solver.solve_step(
            Vec3::new(0.95, 0.0, 0.0),
            Vec3::new(0.15, 0.0, 0.0),
            0.0,
            true,
            1.0 / 60.0,
            probe_ground,
            probe_blocked,
        );
        assert!(res.on_ground);
        assert!((res.position.y - step_h).abs() < 1e-4);
        assert!((res.stepped_up - step_h).abs() < 1e-4);
        assert_eq!(res.stepped_down, 0.0);

        // Wall of height 0.8 (> max_step_height 0.36) blocks movement.
        let wall_h = 0.8;
        let wall_ground = |origin: Vec3, max_dist: f32| {
            let y = if origin.x >= 1.0 { wall_h } else { 0.0 };
            let dist = origin.y - y;
            (dist >= 0.0 && dist <= max_dist).then_some(GroundContact {
                point: Vec3::new(origin.x, y, origin.z),
                normal: Vec3::Y,
                distance: dist,
            })
        };
        let wall_blocked = |feet: Vec3, _r: f32, _h: f32| feet.x >= 1.0 && feet.y < wall_h - 1e-4;

        let blocked = solver.solve_step(
            Vec3::new(0.95, 0.0, 0.0),
            Vec3::new(0.15, 0.0, 0.0),
            0.0,
            true,
            1.0 / 60.0,
            wall_ground,
            wall_blocked,
        );
        assert!((blocked.position.x - 0.95).abs() < 1e-5);
        assert_eq!(blocked.stepped_up, 0.0);
    }

    #[test]
    fn stair_solver_snaps_down_stairs_and_drops_off_high_ledge() {
        let solver = StairSlopeSolver::default();
        let drop_h = 0.30; // <= max_step_down (0.42)

        let stair_ground = |origin: Vec3, max_dist: f32| {
            let y = if origin.x >= 1.0 { 0.0 } else { drop_h };
            let dist = origin.y - y;
            (dist >= 0.0 && dist <= max_dist).then_some(GroundContact {
                point: Vec3::new(origin.x, y, origin.z),
                normal: Vec3::Y,
                distance: dist,
            })
        };

        let down = solver.solve_step(
            Vec3::new(0.95, drop_h, 0.0),
            Vec3::new(0.15, 0.0, 0.0),
            0.0,
            true,
            1.0 / 60.0,
            stair_ground,
            |_, _, _| false,
        );
        assert!(down.on_ground);
        assert!((down.position.y - 0.0).abs() < 1e-4);
        assert!((down.stepped_down - drop_h).abs() < 1e-4);
        assert_eq!(down.velocity.y, 0.0);

        // Ledge drop of 1.5m (> max_step_down) leaves the character airborne.
        let ledge_ground = |origin: Vec3, max_dist: f32| {
            let y = if origin.x >= 1.0 { 0.0 } else { 1.5 };
            let dist = origin.y - y;
            (dist >= 0.0 && dist <= max_dist).then_some(GroundContact {
                point: Vec3::new(origin.x, y, origin.z),
                normal: Vec3::Y,
                distance: dist,
            })
        };
        let air = solver.solve_step(
            Vec3::new(0.95, 1.5, 0.0),
            Vec3::new(0.15, 0.0, 0.0),
            0.0,
            true,
            1.0 / 60.0,
            ledge_ground,
            |_, _, _| false,
        );
        assert!(!air.on_ground);
        assert_eq!(air.stepped_down, 0.0);
    }

    #[test]
    fn interaction_scanner_hysteresis_los_and_hold_trigger() {
        let mut scanner = InteractionScanner::default();
        let door = Interactable {
            id: 1,
            label: "Oak Door".into(),
            verb: "Open".into(),
            position: Vec3::new(0.0, 1.5, -2.0),
            max_range: 3.5,
            cone_cos: 0.85,
            hold_seconds: 0.0,
            priority: 0,
            enabled: true,
        };
        let chest = Interactable {
            id: 2,
            label: "Supply Chest".into(),
            verb: "Loot".into(),
            position: Vec3::new(0.55, 1.5, -2.0),
            max_range: 3.5,
            cone_cos: 0.85,
            hold_seconds: 0.5,
            priority: 0,
            enabled: true,
        };
        let items = [door, chest];
        let eye = Vec3::new(0.0, 1.5, 0.0);

        // Direct look at door triggers instant tap.
        let p = scanner
            .scan(eye, Vec3::NEG_Z, &items, true, false, 0.016, |_, _| true)
            .expect("door focused");
        assert_eq!(p.target_id, 1);
        assert!(p.triggered);
        assert_eq!(p.hold_progress, 1.0);

        // Slight aim shift toward chest stays sticky on door due to hysteresis.
        let slightly_right = Vec3::new(0.28, 0.0, -2.0).normalize();
        let sticky = scanner
            .scan(eye, slightly_right, &items, false, false, 0.016, |_, _| {
                true
            })
            .expect("still focused");
        assert_eq!(sticky.target_id, 1);

        // Clear aim onto chest switches focus and tracks hold progress.
        let at_chest = Vec3::new(0.55, 0.0, -2.0).normalize();
        let h1 = scanner
            .scan(eye, at_chest, &items, true, true, 0.25, |_, _| true)
            .expect("chest focused");
        assert_eq!(h1.target_id, 2);
        assert!(!h1.triggered);
        assert!((h1.hold_progress - 0.5).abs() < 1e-4);

        let h2 = scanner
            .scan(eye, at_chest, &items, false, true, 0.25, |_, _| true)
            .expect("chest triggered");
        assert!(h2.triggered);
        assert!((h2.hold_progress - 1.0).abs() < 1e-4);

        // Continued holding does not double-fire.
        let h3 = scanner
            .scan(eye, at_chest, &items, false, true, 0.25, |_, _| true)
            .expect("chest held");
        assert!(!h3.triggered);

        // Line-of-sight obstruction drops prompt.
        let blocked = scanner.scan(eye, at_chest, &items, false, false, 0.016, |_, _| false);
        assert!(blocked.is_none());
        assert_eq!(scanner.focused_id(), None);
    }

    #[test]
    fn camera_relative_layers_compute_locomotion_aim_and_fp_blend() {
        let mut cam = PresentationCamera::new(PerspectivePreset::first_person());
        // yaw = PI looks along +Z; pitch = -0.4 looks slightly upward (+Y).
        cam.set_angles(std::f32::consts::PI, -0.4);
        let rig = cam.update(1.0 / 60.0, Vec3::ZERO, 1.75, 0.0, true, |_, _, _| None);

        // Character faces +Z (character_yaw = 0.0), moving diagonally forward and right (-X).
        let max_speed = 4.0;
        let vel = Vec3::new(-2.0, 0.0, 4.0);
        let layers = CameraRelativeLayers::compute(&rig, 0.0, vel, max_speed);

        assert!((layers.forward_weight - 1.0).abs() < 1e-4);
        assert!((layers.strafe_weight - 0.5).abs() < 1e-4);
        assert!((layers.upper_body_aim_pitch - 0.4).abs() < 1e-2);
        assert!(layers.upper_body_aim_yaw.abs() < 1e-2);
        assert!((layers.fp_viewmodel_weight - 1.0).abs() < 1e-4);
        assert!((layers.tp_fullbody_weight - 0.0).abs() < 1e-4);
        assert!(layers.hide_head_bone);

        // When pelvis faces 45 degrees off camera, upper_body_aim_yaw captures relative twist.
        let twisted = CameraRelativeLayers::compute(&rig, 0.5, Vec3::ZERO, max_speed);
        assert!((twisted.upper_body_aim_yaw + 0.5).abs() < 1e-2);
    }

    #[test]
    fn surface_probe_trait_adapter_matches_closure_solver() {
        struct FlatFloor;
        impl SurfaceProbe for FlatFloor {
            fn probe_ground(&self, origin: Vec3, max_distance: f32) -> Option<GroundContact> {
                let dist = origin.y;
                (dist >= 0.0 && dist <= max_distance).then_some(GroundContact {
                    point: Vec3::new(origin.x, 0.0, origin.z),
                    normal: Vec3::Y,
                    distance: dist,
                })
            }

            fn probe_blocked(&self, _feet: Vec3, _radius: f32, _height: f32) -> bool {
                false
            }
        }

        let solver = StairSlopeSolver::default();
        let probe = FlatFloor;
        let res = solver.solve_step_with_probe(
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 0.2),
            0.0,
            true,
            0.05,
            &probe,
        );
        assert!(res.on_ground);
        assert!((res.position.z - 0.2).abs() < 1e-5);
        assert!((res.velocity.z - 4.0).abs() < 1e-4);
    }

    #[test]
    fn interaction_scanner_priority_disabled_range_and_hold_cancel() {
        let mut scanner = InteractionScanner::default();
        let low = Interactable {
            id: 10,
            label: "Sign".into(),
            verb: "Read".into(),
            position: Vec3::new(0.0, 1.5, -2.0),
            max_range: 4.0,
            cone_cos: 0.8,
            hold_seconds: 0.0,
            priority: 0,
            enabled: true,
        };
        let high = Interactable {
            id: 11,
            label: "Revive Ally".into(),
            verb: "Revive".into(),
            position: Vec3::new(0.1, 1.5, -2.2),
            max_range: 4.0,
            cone_cos: 0.8,
            hold_seconds: 1.0,
            priority: 2,
            enabled: true,
        };
        let disabled = Interactable {
            id: 12,
            label: "Locked Gate".into(),
            verb: "Unlock".into(),
            position: Vec3::new(0.0, 1.5, -1.5),
            max_range: 4.0,
            cone_cos: 0.8,
            hold_seconds: 0.0,
            priority: 10,
            enabled: false,
        };
        let out_of_range = Interactable {
            id: 13,
            label: "Distant Beacon".into(),
            verb: "Inspect".into(),
            position: Vec3::new(0.0, 1.5, -10.0),
            max_range: 4.0,
            cone_cos: 0.8,
            hold_seconds: 0.0,
            priority: 10,
            enabled: true,
        };
        let items = [low, high, disabled, out_of_range];
        let eye = Vec3::new(0.0, 1.5, 0.0);

        // Higher-priority enabled target in range wins over disabled and distant targets.
        let p1 = scanner
            .scan(eye, Vec3::NEG_Z, &items, true, true, 0.4, |_, _| true)
            .expect("high priority focused");
        assert_eq!(p1.target_id, 11);
        assert!((p1.hold_progress - 0.4).abs() < 1e-4);
        assert!(!p1.triggered);

        // Releasing interact cancels hold progress cleanly.
        let p2 = scanner
            .scan(eye, Vec3::NEG_Z, &items, false, false, 0.1, |_, _| true)
            .expect("still focused");
        assert_eq!(p2.target_id, 11);
        assert_eq!(p2.hold_progress, 0.0);
        assert!(!p2.triggered);
    }

    #[test]
    fn stair_solver_jump_landing_and_ramp_descent() {
        let solver = StairSlopeSolver::default();

        // Jumping upward leaves the ground immediately.
        let flat = |origin: Vec3, max_dist: f32| {
            let dist = origin.y;
            (dist >= 0.0 && dist <= max_dist).then_some(GroundContact {
                point: Vec3::new(origin.x, 0.0, origin.z),
                normal: Vec3::Y,
                distance: dist,
            })
        };
        let jump = solver.solve_step(
            Vec3::ZERO,
            Vec3::new(0.05, 0.0, 0.0),
            5.0,
            true,
            0.05,
            flat,
            |_, _, _| false,
        );
        assert!(!jump.on_ground);
        assert!((jump.position.y - 0.25).abs() < 1e-5);
        assert!((jump.velocity.y - 5.0).abs() < 1e-5);

        // Falling onto floor lands cleanly at y = 0.0.
        let land = solver.solve_step(
            Vec3::new(0.1, 0.1, 0.0),
            Vec3::ZERO,
            -4.0,
            false,
            0.05,
            flat,
            |_, _, _| false,
        );
        assert!(land.on_ground);
        assert!(land.position.y.abs() < 1e-5);
        assert_eq!(land.velocity.y, 0.0);

        // Descending a 25-degree ramp stays glued without airborne bounce.
        let angle = 25.0_f32.to_radians();
        let tan_a = angle.tan();
        let normal = Vec3::new(angle.sin(), angle.cos(), 0.0).normalize();
        let ramp = |origin: Vec3, max_dist: f32| {
            let y = (3.0 - origin.x).max(0.0) * tan_a;
            let dist = origin.y - y;
            (dist >= 0.0 && dist <= max_dist).then_some(GroundContact {
                point: Vec3::new(origin.x, y, origin.z),
                normal,
                distance: dist,
            })
        };
        let start = Vec3::new(1.0, 2.0 * tan_a, 0.0);
        let desc = solver.solve_step(
            start,
            Vec3::new(0.12, 0.0, 0.0),
            0.0,
            true,
            1.0 / 60.0,
            ramp,
            |_, _, _| false,
        );
        assert!(desc.on_ground);
        assert!(desc.position.y < start.y);
        assert!((desc.position.y - (3.0 - desc.position.x) * tan_a).abs() < 1e-4);
    }

    #[test]
    fn over_shoulder_offset_and_zero_dt_safety() {
        let mut cam = PresentationCamera::new(PerspectivePreset::over_shoulder());
        let out = cam.update(0.0, Vec3::ZERO, 1.75, 0.0, true, |_, _, _| None);
        // At yaw = 0, right is +X and back is +Z, so over-shoulder eye is shifted +X and +Z.
        assert!(out.eye.x > 0.35);
        assert!(out.eye.z > 1.5);
        assert!(!out.hide_local_head);
        assert!(out.camera.eye().distance(out.eye) < 1e-4);
    }

    #[test]
    fn serde_roundtrip_presentation_types() {
        let preset = PerspectivePreset::over_shoulder();
        let json = serde_json::to_string(&preset).expect("serialize preset");
        let back: PerspectivePreset = serde_json::from_str(&json).expect("deserialize preset");
        assert_eq!(preset, back);

        let tcfg = TraversalConfig::default();
        let json = serde_json::to_string(&tcfg).expect("serialize traversal config");
        let back: TraversalConfig = serde_json::from_str(&json).expect("deserialize traversal");
        assert_eq!(tcfg, back);

        let layers = CameraRelativeLayers {
            forward_weight: 0.75,
            strafe_weight: -0.25,
            upper_body_aim_pitch: 0.3,
            upper_body_aim_yaw: -0.2,
            fp_viewmodel_weight: 0.5,
            tp_fullbody_weight: 0.5,
            hide_head_bone: false,
        };
        let json = serde_json::to_string(&layers).expect("serialize layers");
        let back: CameraRelativeLayers = serde_json::from_str(&json).expect("deserialize layers");
        assert_eq!(layers, back);
    }
}
