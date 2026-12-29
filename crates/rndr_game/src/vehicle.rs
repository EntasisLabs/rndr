//! Multi-wheel raycast suspension vehicle dynamics built on top of
//! [`crate::physics::PhysicsEngine`].
//!
//! # Coordinate Convention
//!
//! Vehicles follow `rndr_game`'s right-handed Y-up convention:
//! - Chassis local `+Z` is forward, `+Y` is up, and `+X` is left.
//! - Suspension rays cast along chassis local `-Y`.
//! - Positive [`VehicleInput::steer`] steers left (`+Y` yaw, counter-clockwise when viewed from
//!   above); negative [`VehicleInput::steer`] steers right (`-Y` yaw).

use std::f32::consts::FRAC_PI_2;

use rndr_motion::glam::{Quat, Vec3};

use crate::physics::{BodyDesc, BodyId, CollisionGroup, PhysicsEngine};

/// Minimum positive geometric dimension used to prevent degenerate divisions.
const MIN_POSITIVE: f32 = 1e-4;
/// Minimum surface normal dot product with chassis up for a raycast hit to count as driveable.
const MIN_GROUND_UP_DOT: f32 = 0.2;
/// Fraction of lateral grip retained while the handbrake is engaged.
const HANDBRAKE_LATERAL_GRIP_SCALE: f32 = 0.35;
/// Passive rolling resistance coefficient relative to wheel normal load.
const ROLLING_RESISTANCE_COEFF: f32 = 0.015;
/// Fraction of exact single-step lateral slip impulse applied per step for non-oscillating grip.
const LATERAL_IMPULSE_RESPONSE: f32 = 0.80;
/// Maximum suspension force multiple over static full-travel spring load to guard against step spikes.
const MAX_SUSPENSION_FORCE_FACTOR: f32 = 3.0;
/// Progressive bump-stop stiffness multiplier applied if a wheel bottoms out past `max_travel`.
const BUMP_STOP_STIFFNESS_MULTIPLIER: f32 = 2.0;

/// Static configuration of a single raycast-suspended wheel attached to a vehicle chassis.
#[derive(Clone, Debug, PartialEq)]
pub struct WheelSpec {
    /// Human-readable wheel identifier (for example `"FL"`, `"RR"`, or `"Main_L"`).
    pub name: String,
    /// Suspension top-mount hardpoint in chassis-local space (`+Z` forward, `+Y` up, `+X` left).
    pub attach_local: Vec3,
    /// Uncompressed suspension strut length from [`Self::attach_local`] to the wheel hub center.
    pub suspension_rest_length: f32,
    /// Maximum upward compression travel of the suspension strut (`<= suspension_rest_length`).
    pub max_travel: f32,
    /// Distance from the wheel hub center to the outer tire tread contact patch.
    pub wheel_extent: f32,
    /// Linear suspension spring stiffness (`N/m`).
    pub spring_stiffness: f32,
    /// Linear suspension damper coefficient (`N·s/m`).
    pub spring_damping: f32,
    /// Whether this wheel pivots around chassis local `+Y` in response to steering input.
    pub is_steerable: bool,
    /// Whether this wheel receives engine drive force under throttle input.
    pub is_driven: bool,
    /// Lateral tire grip coefficient controlling cornering force capacity.
    pub grip_lateral: f32,
    /// Longitudinal tire grip coefficient controlling acceleration and braking traction capacity.
    pub grip_longitudinal: f32,
    /// Optional axle group pairing left/right wheels for anti-roll bar load transfer.
    pub axle_group: Option<u8>,
}

/// Complete chassis, drivetrain, steering, and suspension specification for a [`VehicleRig`].
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleSpec {
    /// Human-readable vehicle preset or configuration name.
    pub name: String,
    /// Half-extents `(hx, hy, hz)` of the rigid-body chassis box collider.
    pub chassis_half_extents: Vec3,
    /// Total rigid-body mass of the chassis in kilograms.
    pub chassis_mass: f32,
    /// Maximum front wheel steering deflection in radians.
    pub max_steer_rad: f32,
    /// Peak combined longitudinal drive force (`N`) distributed across driven wheels.
    pub engine_force: f32,
    /// Peak combined service braking force (`N`) distributed across grounded wheels.
    pub brake_force: f32,
    /// Top forward speed (`m/s`) beyond which throttle drive force tapers to zero.
    pub max_speed: f32,
    /// Anti-roll bar transfer stiffness (`N` per unit normalized compression difference).
    pub anti_roll_stiffness: f32,
    /// Passive linear velocity damping applied to the chassis body.
    pub linear_damping: f32,
    /// Passive angular velocity damping applied to the chassis body.
    pub angular_damping: f32,
    /// Ordered list of wheel suspension units mounted on the chassis.
    pub wheels: Vec<WheelSpec>,
}

impl VehicleSpec {
    /// Returns a tuned 4-wheel all-wheel-drive independent-suspension offroad rover (`FL`, `FR`,
    /// `RL`, `RR`) with front Ackermann steering and paired front/rear anti-roll bars.
    ///
    /// Spring stiffness and damping are tuned to ~38% static compression and ~0.8 damping ratio
    /// so the chassis settles smoothly without bouncing or tipping on flat ground and undulating
    /// [`rndr_motion::TerrainTile`] surfaces.
    pub fn offroad_rover() -> Self {
        let make_wheel = |name: &str, x: f32, z: f32, is_steerable: bool, axle: u8| WheelSpec {
            name: name.to_string(),
            attach_local: Vec3::new(x, -0.15, z),
            suspension_rest_length: 0.55,
            max_travel: 0.35,
            wheel_extent: 0.42,
            spring_stiffness: 22_000.0,
            spring_damping: 4_200.0,
            is_steerable,
            is_driven: true,
            grip_lateral: 1.6,
            grip_longitudinal: 1.5,
            axle_group: Some(axle),
        };

        Self {
            name: "Offroad Rover".to_string(),
            chassis_half_extents: Vec3::new(0.95, 0.35, 1.85),
            chassis_mass: 1_200.0,
            max_steer_rad: 0.52,
            engine_force: 12_000.0,
            brake_force: 16_000.0,
            max_speed: 22.0,
            anti_roll_stiffness: 6_500.0,
            linear_damping: 0.12,
            angular_damping: 0.45,
            wheels: vec![
                make_wheel("FL", 0.90, 1.45, true, 0),
                make_wheel("FR", -0.90, 1.45, true, 0),
                make_wheel("RL", 0.90, -1.45, false, 1),
                make_wheel("RR", -0.90, -1.45, false, 1),
            ],
        }
    }

    /// Returns a tuned 4-point suspension industrial crawler inspired by `AXLE_07`: two wide main
    /// mid-chassis drive wheels paired on a heavy anti-roll axle plus front and rear steerable
    /// stabilizer outriggers, combining differential/tank torque vectoring with Ackermann steering
    /// and high hill-climbing drive force.
    pub fn axle_mech_crawler() -> Self {
        let main_wheel = |name: &str, x: f32| WheelSpec {
            name: name.to_string(),
            attach_local: Vec3::new(x, -0.04, 0.0),
            suspension_rest_length: 0.66,
            max_travel: 0.42,
            wheel_extent: 0.56,
            spring_stiffness: 44_000.0,
            spring_damping: 9_000.0,
            is_steerable: false,
            is_driven: true,
            grip_lateral: 1.9,
            grip_longitudinal: 2.2,
            axle_group: Some(0),
        };

        let outrigger = |name: &str, z: f32| WheelSpec {
            name: name.to_string(),
            attach_local: Vec3::new(0.0, -0.22, z),
            suspension_rest_length: 0.66,
            max_travel: 0.42,
            wheel_extent: 0.38,
            spring_stiffness: 29_500.0,
            spring_damping: 6_000.0,
            is_steerable: true,
            is_driven: true,
            grip_lateral: 1.5,
            grip_longitudinal: 1.7,
            axle_group: None,
        };

        Self {
            name: "AXLE_07 Mech Crawler".to_string(),
            chassis_half_extents: Vec3::new(1.05, 0.45, 1.45),
            chassis_mass: 2_400.0,
            max_steer_rad: 0.48,
            engine_force: 32_000.0,
            brake_force: 36_000.0,
            max_speed: 14.0,
            anti_roll_stiffness: 12_000.0,
            linear_damping: 0.18,
            angular_damping: 0.65,
            wheels: vec![
                main_wheel("Main_L", 1.35),
                main_wheel("Main_R", -1.35),
                outrigger("Front_Outrigger", 1.60),
                outrigger("Rear_Outrigger", -1.60),
            ],
        }
    }
}

/// Per-frame driver control inputs passed to [`VehicleRig::step`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleInput {
    /// Longitudinal drive demand in `[-1.0, 1.0]` (`> 0` forward, `< 0` reverse).
    pub throttle: f32,
    /// Service brake demand in `[0.0, 1.0]`.
    pub brake: f32,
    /// Steering demand in `[-1.0, 1.0]` (`> 0` steers left / `+Y` yaw, `< 0` steers right / `-Y` yaw).
    pub steer: f32,
    /// Engages locking braking and reduced lateral tire grip for handbrake stops or slides.
    pub handbrake: bool,
}

/// Live per-wheel suspension, contact, and rotation telemetry updated each [`VehicleRig::step`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelState {
    /// `true` when this wheel's downward ray struck a driveable surface within suspension reach.
    pub grounded: bool,
    /// Normalized spring compression in `[0.0, 1.0]` (`0.0` fully extended, `1.0` fully compressed).
    pub compression: f32,
    /// Current distance from the chassis hardpoint to the wheel hub center along chassis `-Y`.
    pub suspension_length: f32,
    /// World-space tire contact point on the struck surface (or full-extension tip when airborne).
    pub contact_point: Vec3,
    /// Unit outward surface normal at [`Self::contact_point`] (or chassis up when airborne).
    pub contact_normal: Vec3,
    /// Cumulative rolling spin angle around the wheel's local X axle in radians.
    pub spin_angle: f32,
    /// Current steering yaw angle around chassis local `+Y` in radians.
    pub steer_angle: f32,
}

/// World-space hub pose for rendering a visual wheel mesh in [`rndr_motion::Scene3d`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelTransform {
    /// World-space center position of the wheel hub.
    pub position: Vec3,
    /// World-space orientation incorporating chassis pose, steering yaw, and rolling spin.
    pub rotation: Quat,
    /// `true` when the wheel is currently in contact with the ground.
    pub grounded: bool,
}

/// Active multi-wheel raycast suspension vehicle instance bound to a dynamic chassis [`BodyId`].
#[derive(Clone, Debug)]
pub struct VehicleRig {
    chassis: BodyId,
    spec: VehicleSpec,
    wheel_states: Vec<WheelState>,
    prev_suspension_lengths: Vec<f32>,
    prev_grounded: Vec<bool>,
}

/// Intermediate per-wheel suspension sample computed during [`VehicleRig::step`] before anti-roll
/// bar transfer and tire force application.
struct WheelStepSample {
    grounded: bool,
    attach_world: Vec3,
    contact_point: Vec3,
    contact_normal: Vec3,
    suspension_length: f32,
    compression: f32,
    suspension_force: f32,
    steer_angle: f32,
    wheel_extent: f32,
}

impl VehicleRig {
    /// Validates `spec`, spawns a dynamic chassis rigid body on [`CollisionGroup::LAYER_VEHICLE`]
    /// with CCD and configured damping, and returns the initialized [`VehicleRig`].
    pub fn spawn(
        physics: &mut PhysicsEngine,
        spec: VehicleSpec,
        position: Vec3,
        rotation: Quat,
    ) -> Result<Self, String> {
        validate_spawn_inputs(&spec, position, rotation)?;

        let linear_damping = sanitize_non_neg(spec.linear_damping);
        let angular_damping = sanitize_non_neg(spec.angular_damping);
        let desc = BodyDesc::dynamic_box(position, spec.chassis_half_extents, spec.chassis_mass)
            .with_rotation(rotation.normalize())
            .with_collision_group(CollisionGroup::new(CollisionGroup::LAYER_VEHICLE, u32::MAX))
            .with_damping(linear_damping, angular_damping)
            .with_restitution(0.0)
            .with_friction(0.4)
            .with_ccd(true);
        let chassis = physics.add_body(desc);

        let wheel_count = spec.wheels.len();
        let wheel_states = spec
            .wheels
            .iter()
            .map(|w| WheelState {
                grounded: false,
                compression: 0.0,
                suspension_length: w.suspension_rest_length,
                contact_point: Vec3::ZERO,
                contact_normal: Vec3::Y,
                spin_angle: 0.0,
                steer_angle: 0.0,
            })
            .collect();
        let prev_suspension_lengths = spec
            .wheels
            .iter()
            .map(|w| w.suspension_rest_length)
            .collect();
        let prev_grounded = vec![false; wheel_count];

        Ok(Self {
            chassis,
            spec,
            wheel_states,
            prev_suspension_lengths,
            prev_grounded,
        })
    }

    /// Returns the opaque [`BodyId`] of the vehicle's dynamic chassis body.
    pub fn chassis_body(&self) -> BodyId {
        self.chassis
    }

    /// Returns the immutable [`VehicleSpec`] governing this vehicle's chassis and wheels.
    pub fn spec(&self) -> &VehicleSpec {
        &self.spec
    }

    /// Returns the per-wheel telemetry slice updated by the most recent [`Self::step`].
    pub fn wheel_states(&self) -> &[WheelState] {
        &self.wheel_states
    }

    /// Returns the number of wheels currently in contact with a driveable surface.
    pub fn grounded_wheel_count(&self) -> usize {
        self.wheel_states.iter().filter(|w| w.grounded).count()
    }

    /// Returns the chassis's current signed forward speed (`m/s`) along chassis local `+Z`.
    ///
    /// Returns `0.0` if the chassis body has been removed from `physics`.
    pub fn forward_speed(&self, physics: &PhysicsEngine) -> f32 {
        let Some(body) = physics.body(self.chassis) else {
            return 0.0;
        };
        let forward = sanitize_quat(body.rotation) * Vec3::Z;
        body.linear_velocity.dot(forward)
    }

    /// Evaluates suspension raycasts, spring-damper + anti-roll forces, Ackermann & differential
    /// steering, and longitudinal/lateral tire forces, queuing them onto the chassis rigid body
    /// in `physics` for the upcoming [`PhysicsEngine::step`].
    ///
    /// Non-finite or non-positive `dt` values, or calls after [`Self::despawn`], are safely ignored.
    pub fn step(&mut self, physics: &mut PhysicsEngine, input: VehicleInput, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let Some(body) = physics.body(self.chassis) else {
            return;
        };

        let chassis_pos = body.position;
        let chassis_rot = sanitize_quat(body.rotation);
        let lin_vel = body.linear_velocity;
        let ang_vel = body.angular_velocity;
        let chassis_up = chassis_rot * Vec3::Y;
        let chassis_down = -chassis_up;

        let throttle = sanitize_clamped(input.throttle, -1.0, 1.0);
        let brake = sanitize_clamped(input.brake, 0.0, 1.0);
        let steer = sanitize_clamped(input.steer, -1.0, 1.0);
        let handbrake = input.handbrake;

        let wheel_count = self.spec.wheels.len();
        if wheel_count == 0 {
            return;
        }

        let (wheelbase, has_front_steerable) = compute_steering_geometry(&self.spec.wheels);
        let max_steer = sanitize_non_neg(self.spec.max_steer_rad).min(FRAC_PI_2 * 0.9);
        let ray_filter = !CollisionGroup::LAYER_SENSOR;

        // Pass 1: Cast downward rays and compute spring-damper suspension forces.
        let mut samples = Vec::with_capacity(wheel_count);
        let mut grounded_count = 0usize;

        for (idx, wheel) in self.spec.wheels.iter().enumerate() {
            let rest_len = wheel.suspension_rest_length.max(MIN_POSITIVE);
            let max_travel = wheel.max_travel.clamp(MIN_POSITIVE, rest_len);
            let wheel_extent = wheel.wheel_extent.max(MIN_POSITIVE);
            let min_len = rest_len - max_travel;

            let steer_angle =
                compute_wheel_steer_angle(wheel, steer, max_steer, wheelbase, has_front_steerable);
            let attach_world = chassis_pos + chassis_rot * wheel.attach_local;
            let max_ray_dist = rest_len + wheel_extent;

            let valid_hit = physics
                .raycast_filtered(
                    attach_world,
                    chassis_down,
                    max_ray_dist,
                    ray_filter,
                    Some(self.chassis),
                )
                .filter(|hit| {
                    hit.distance.is_finite()
                        && hit.point.is_finite()
                        && hit.normal.is_finite()
                        && hit.normal.dot(chassis_up) >= MIN_GROUND_UP_DOT
                });

            if let Some(hit) = valid_hit {
                grounded_count += 1;
                let raw_len = hit.distance - wheel_extent;
                let susp_len = raw_len.clamp(min_len, rest_len);
                let comp_dist = (rest_len - susp_len).clamp(0.0, max_travel);
                let compression = (comp_dist / max_travel).clamp(0.0, 1.0);
                let bottom_out = (min_len - raw_len).max(0.0);

                // Extension velocity d(L)/dt: negative while compressing, positive while rebounding.
                // Using hardpoint velocity on initial touchdown avoids an artificial single-step spike.
                let extension_vel = if self.prev_grounded[idx] {
                    (susp_len - self.prev_suspension_lengths[idx]) / dt
                } else {
                    let r_attach = attach_world - chassis_pos;
                    let v_attach = lin_vel + ang_vel.cross(r_attach);
                    v_attach.dot(chassis_up)
                }
                .clamp(-12.0, 12.0);

                let stiffness = sanitize_non_neg(wheel.spring_stiffness);
                let damping = sanitize_non_neg(wheel.spring_damping);
                let spring_force =
                    stiffness * comp_dist + stiffness * BUMP_STOP_STIFFNESS_MULTIPLIER * bottom_out;
                let damper_force = damping * extension_vel;
                let max_susp_force = (stiffness * max_travel * MAX_SUSPENSION_FORCE_FACTOR)
                    .max(self.spec.chassis_mass * 30.0);
                let suspension_force = (spring_force - damper_force).clamp(0.0, max_susp_force);

                let contact_normal = hit.normal.normalize_or_zero();
                let contact_normal = if contact_normal.length_squared() > 0.5 {
                    contact_normal
                } else {
                    chassis_up
                };

                samples.push(WheelStepSample {
                    grounded: true,
                    attach_world,
                    contact_point: hit.point,
                    contact_normal,
                    suspension_length: susp_len,
                    compression,
                    suspension_force,
                    steer_angle,
                    wheel_extent,
                });
            } else {
                samples.push(WheelStepSample {
                    grounded: false,
                    attach_world,
                    contact_point: attach_world + chassis_down * max_ray_dist,
                    contact_normal: chassis_up,
                    suspension_length: rest_len,
                    compression: 0.0,
                    suspension_force: 0.0,
                    steer_angle,
                    wheel_extent,
                });
            }
        }

        // Pass 2: Anti-roll bar load transfer across paired `axle_group` wheels.
        let anti_roll_stiffness = sanitize_non_neg(self.spec.anti_roll_stiffness);
        if anti_roll_stiffness > 0.0 {
            apply_anti_roll_forces(&self.spec.wheels, &mut samples, anti_roll_stiffness);
        }

        // Pass 3: Tire longitudinal & lateral forces, chassis force application, and telemetry.
        let driven_count = self
            .spec
            .wheels
            .iter()
            .filter(|w| w.is_driven)
            .count()
            .max(1);
        let max_speed = sanitize_non_neg(self.spec.max_speed).max(0.1);
        let max_reverse_speed = max_speed * 0.5;
        let engine_force_total = sanitize_non_neg(self.spec.engine_force);
        let brake_force_total = sanitize_non_neg(self.spec.brake_force);
        let chassis_mass = self.spec.chassis_mass.max(MIN_POSITIVE);

        let hx = self.spec.chassis_half_extents.x.max(0.1);
        let hz = self.spec.chassis_half_extents.z.max(0.1);
        let yaw_inertia = (chassis_mass * (hx * hx + hz * hz) / 3.0).max(1.0);
        let m_wheel = chassis_mass / grounded_count.max(1) as f32;

        for (idx, (wheel, sample)) in self.spec.wheels.iter().zip(samples.iter()).enumerate() {
            if sample.grounded {
                let r_contact = sample.contact_point - chassis_pos;
                let v_point = lin_vel + ang_vel.cross(r_contact);

                let wheel_steer_rot = Quat::from_rotation_y(sample.steer_angle);
                let raw_forward = chassis_rot * (wheel_steer_rot * Vec3::Z);
                let projected_forward =
                    raw_forward - sample.contact_normal * raw_forward.dot(sample.contact_normal);
                let wheel_forward = if projected_forward.length_squared() > 1e-6 {
                    projected_forward.normalize()
                } else {
                    raw_forward.normalize_or_zero()
                };
                let wheel_side = sample
                    .contact_normal
                    .cross(wheel_forward)
                    .normalize_or_zero();

                let v_forward = v_point.dot(wheel_forward);
                let v_lateral = v_point.dot(wheel_side);

                let normal_load = sample.suspension_force;
                let mu_long = sanitize_non_neg(wheel.grip_longitudinal);
                let mu_lat = sanitize_non_neg(wheel.grip_lateral)
                    * if handbrake {
                        HANDBRAKE_LATERAL_GRIP_SCALE
                    } else {
                        1.0
                    };
                let f_long_max = normal_load * mu_long;
                let f_lat_max = normal_load * mu_lat;

                // Longitudinal drive force (with speed governor & differential/tank torque vectoring).
                let drive_force = if wheel.is_driven && !handbrake {
                    let per_wheel_engine = engine_force_total / driven_count as f32;
                    let is_side_non_steerable =
                        !wheel.is_steerable && wheel.attach_local.x.abs() > 0.1;
                    let is_mid_diff_wheel =
                        is_side_non_steerable && wheel.attach_local.z.abs() < 0.35;

                    if throttle > 1e-4 {
                        let speed_scale = speed_governor_scale(v_forward, max_speed);
                        let diff_scale = differential_drive_scale(
                            wheel.attach_local.x,
                            steer,
                            is_side_non_steerable,
                            is_mid_diff_wheel,
                        );
                        throttle * per_wheel_engine * speed_scale * diff_scale
                    } else if throttle < -1e-4 {
                        let speed_scale = speed_governor_scale(-v_forward, max_reverse_speed);
                        let diff_scale = differential_drive_scale(
                            wheel.attach_local.x,
                            -steer,
                            is_side_non_steerable,
                            is_mid_diff_wheel,
                        );
                        throttle * per_wheel_engine * speed_scale * diff_scale
                    } else if is_mid_diff_wheel && steer.abs() > 1e-3 && brake < 1e-3 {
                        // Neutral-turn differential assist for wide mid-mounted crawler wheels.
                        -wheel.attach_local.x.signum() * steer * per_wheel_engine * 0.45
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };

                // Service brake + handbrake (capped to prevent single-step velocity reversal).
                let brake_demand = if handbrake { 1.0 } else { brake };
                let brake_force = if brake_demand > 1e-4 && v_forward.abs() > 1e-4 {
                    let desired = brake_demand * (brake_force_total / grounded_count.max(1) as f32);
                    let stop_cap = (v_forward.abs() * m_wheel / dt) * 0.90;
                    -v_forward.signum() * desired.min(stop_cap)
                } else {
                    0.0
                };

                // Mild rolling resistance when moving freely.
                let rolling_drag = if v_forward.abs() > 1e-4 {
                    let drag = (normal_load * ROLLING_RESISTANCE_COEFF)
                        .min((v_forward.abs() * m_wheel / dt) * 0.50);
                    -v_forward.signum() * drag
                } else {
                    0.0
                };

                let mut f_long =
                    (drive_force + brake_force + rolling_drag).clamp(-f_long_max, f_long_max);

                // Lateral tire friction using combined linear + yaw effective mass so corners stay
                // crisp and never oscillate or explode.
                let r_horiz_sq = wheel.attach_local.x * wheel.attach_local.x
                    + wheel.attach_local.z * wheel.attach_local.z;
                let inv_m_eff =
                    (1.0 / chassis_mass + r_horiz_sq / yaw_inertia) * grounded_count.max(1) as f32;
                let desired_lat = -v_lateral * (LATERAL_IMPULSE_RESPONSE / (inv_m_eff * dt));
                let mut f_lat = desired_lat.clamp(-f_lat_max, f_lat_max);

                // Combined traction ellipse clamp so longitudinal + lateral force stays physical.
                if f_long_max > MIN_POSITIVE && f_lat_max > MIN_POSITIVE {
                    let nl = f_long / f_long_max;
                    let ns = f_lat / f_lat_max;
                    let norm_sq = nl * nl + ns * ns;
                    if norm_sq > 1.0 {
                        let inv_norm = 1.0 / norm_sq.sqrt();
                        f_long *= inv_norm;
                        f_lat *= inv_norm;
                    }
                }

                let total_force = sample.contact_normal * sample.suspension_force
                    + wheel_forward * f_long
                    + wheel_side * f_lat;
                // Apply single-step impulse `F * dt` rather than `apply_force_at_point` because
                // Rapier's `user_force` / `user_torque` persist across `PhysicsEngine::step` calls.
                physics.apply_impulse_at_point(self.chassis, total_force * dt, sample.attach_world);

                // Advance wheel rolling angle from tire ground speed (locked under handbrake).
                let spin_rate = if handbrake {
                    0.0
                } else {
                    v_forward / sample.wheel_extent
                };
                self.wheel_states[idx].spin_angle += spin_rate * dt;
            }

            let state = &mut self.wheel_states[idx];
            state.grounded = sample.grounded;
            state.compression = sample.compression;
            state.suspension_length = sample.suspension_length;
            state.contact_point = sample.contact_point;
            state.contact_normal = sample.contact_normal;
            state.steer_angle = sample.steer_angle;

            self.prev_suspension_lengths[idx] = sample.suspension_length;
            self.prev_grounded[idx] = sample.grounded;
        }
    }

    /// Computes world-space wheel hub transforms ready for rendering visual wheels on
    /// [`rndr_motion::Scene3d`].
    ///
    /// Returns an empty vector if the chassis body has been despawned or removed from `physics`.
    pub fn wheel_world_transforms(&self, physics: &PhysicsEngine) -> Vec<WheelTransform> {
        let Some(body) = physics.body(self.chassis) else {
            return Vec::new();
        };
        let chassis_rot = sanitize_quat(body.rotation);
        let chassis_down = -(chassis_rot * Vec3::Y);

        self.spec
            .wheels
            .iter()
            .zip(self.wheel_states.iter())
            .map(|(wheel, state)| {
                let attach_world = body.position + chassis_rot * wheel.attach_local;
                let position = attach_world + chassis_down * state.suspension_length;
                let wheel_local_rot = Quat::from_rotation_y(state.steer_angle)
                    * Quat::from_rotation_x(state.spin_angle);
                let rotation = (chassis_rot * wheel_local_rot).normalize();
                WheelTransform {
                    position,
                    rotation,
                    grounded: state.grounded,
                }
            })
            .collect()
    }

    /// Removes the vehicle's chassis rigid body from `physics` and clears grounded telemetry.
    pub fn despawn(&mut self, physics: &mut PhysicsEngine) {
        physics.remove_body(self.chassis);
        for (idx, state) in self.wheel_states.iter_mut().enumerate() {
            state.grounded = false;
            state.compression = 0.0;
            self.prev_grounded[idx] = false;
        }
    }
}

/// Validates spawn arguments and every wheel configuration before inserting a chassis rigid body.
fn validate_spawn_inputs(spec: &VehicleSpec, position: Vec3, rotation: Quat) -> Result<(), String> {
    if !position.is_finite() {
        return Err("vehicle spawn position must be finite".to_string());
    }
    if !rotation.is_finite() || rotation.length_squared() <= 1e-8 {
        return Err("vehicle spawn rotation must be a finite non-zero quaternion".to_string());
    }
    if !spec.chassis_half_extents.is_finite()
        || spec.chassis_half_extents.x <= 0.0
        || spec.chassis_half_extents.y <= 0.0
        || spec.chassis_half_extents.z <= 0.0
    {
        return Err(
            "vehicle chassis_half_extents must be finite and strictly positive".to_string(),
        );
    }
    if !spec.chassis_mass.is_finite() || spec.chassis_mass <= 0.0 {
        return Err("vehicle chassis_mass must be finite and strictly positive".to_string());
    }
    if spec.wheels.is_empty() {
        return Err("vehicle spec must define at least one wheel".to_string());
    }
    for (idx, wheel) in spec.wheels.iter().enumerate() {
        if !wheel.attach_local.is_finite() {
            return Err(format!(
                "wheel[{idx}] ('{}') attach_local must be finite",
                wheel.name
            ));
        }
        if !wheel.suspension_rest_length.is_finite() || wheel.suspension_rest_length <= 0.0 {
            return Err(format!(
                "wheel[{idx}] ('{}') suspension_rest_length must be finite and positive",
                wheel.name
            ));
        }
        if !wheel.max_travel.is_finite() || wheel.max_travel <= 0.0 {
            return Err(format!(
                "wheel[{idx}] ('{}') max_travel must be finite and positive",
                wheel.name
            ));
        }
        if !wheel.wheel_extent.is_finite() || wheel.wheel_extent <= 0.0 {
            return Err(format!(
                "wheel[{idx}] ('{}') wheel_extent must be finite and positive",
                wheel.name
            ));
        }
        if !wheel.spring_stiffness.is_finite() || wheel.spring_stiffness < 0.0 {
            return Err(format!(
                "wheel[{idx}] ('{}') spring_stiffness must be finite and non-negative",
                wheel.name
            ));
        }
        if !wheel.spring_damping.is_finite() || wheel.spring_damping < 0.0 {
            return Err(format!(
                "wheel[{idx}] ('{}') spring_damping must be finite and non-negative",
                wheel.name
            ));
        }
    }
    Ok(())
}

/// Computes longitudinal wheelbase and whether any front-mounted (`z > 0.1`) wheel is steerable.
fn compute_steering_geometry(wheels: &[WheelSpec]) -> (f32, bool) {
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    let mut has_front_steerable = false;
    for wheel in wheels {
        min_z = min_z.min(wheel.attach_local.z);
        max_z = max_z.max(wheel.attach_local.z);
        if wheel.is_steerable && wheel.attach_local.z > 0.1 {
            has_front_steerable = true;
        }
    }
    let wheelbase = if min_z.is_finite() && max_z.is_finite() {
        (max_z - min_z).max(0.0)
    } else {
        0.0
    };
    (wheelbase, has_front_steerable)
}

/// Computes an individual wheel's steering angle using Ackermann geometry for side-mounted axles
/// and rear counter-steering when both front and rear steerable wheels are present.
fn compute_wheel_steer_angle(
    wheel: &WheelSpec,
    steer_input: f32,
    max_steer_rad: f32,
    wheelbase: f32,
    has_front_steerable: bool,
) -> f32 {
    if !wheel.is_steerable || max_steer_rad <= 1e-6 || steer_input.abs() <= 1e-6 {
        return 0.0;
    }

    let is_rear = wheel.attach_local.z < -0.1;
    let base_angle = if is_rear {
        if has_front_steerable {
            -steer_input * max_steer_rad * 0.5
        } else {
            -steer_input * max_steer_rad
        }
    } else {
        steer_input * max_steer_rad
    };

    let half_track = wheel.attach_local.x.abs();
    if half_track <= 1e-3 || wheelbase <= 1e-3 || base_angle.abs() <= 1e-4 {
        return base_angle;
    }

    // Ackermann adjustment: inner wheel turns sharper than outer wheel around the turn center.
    let turn_pivot_dist = wheelbase / base_angle.abs().tan();
    let is_inner = (base_angle > 0.0 && wheel.attach_local.x > 0.0)
        || (base_angle < 0.0 && wheel.attach_local.x < 0.0);
    let adjusted_dist = if is_inner {
        (turn_pivot_dist - half_track).max(0.25)
    } else {
        turn_pivot_dist + half_track
    };
    let ackermann = wheelbase.atan2(adjusted_dist).min(FRAC_PI_2 * 0.92);
    ackermann.copysign(base_angle)
}

/// Transfers suspension load across wheels sharing the same `axle_group` to resist body roll.
fn apply_anti_roll_forces(
    wheels: &[WheelSpec],
    samples: &mut [WheelStepSample],
    anti_roll_stiffness: f32,
) {
    let mut visited = vec![false; wheels.len()];
    for i in 0..wheels.len() {
        if visited[i] {
            continue;
        }
        let Some(group_id) = wheels[i].axle_group else {
            continue;
        };

        let mut group_indices = Vec::new();
        let mut comp_sum = 0.0_f32;
        for j in i..wheels.len() {
            if wheels[j].axle_group == Some(group_id) {
                visited[j] = true;
                group_indices.push(j);
                comp_sum += if samples[j].grounded {
                    samples[j].compression
                } else {
                    0.0
                };
            }
        }
        if group_indices.len() < 2 {
            continue;
        }

        let mean_comp = comp_sum / group_indices.len() as f32;
        for &idx in &group_indices {
            if !samples[idx].grounded {
                continue;
            }
            // For a standard 2-wheel axle, `2 * (comp_a - mean) == comp_a - comp_b`.
            let delta = 2.0 * (samples[idx].compression - mean_comp);
            let transfer = delta * anti_roll_stiffness;
            samples[idx].suspension_force = (samples[idx].suspension_force + transfer).max(0.0);
        }
    }
}

/// Smoothly tapers drive force to zero as wheel speed approaches `limit`.
fn speed_governor_scale(speed_along_drive: f32, limit: f32) -> f32 {
    if speed_along_drive >= limit {
        return 0.0;
    }
    let taper_start = limit * 0.90;
    if speed_along_drive <= taper_start {
        1.0
    } else {
        ((limit - speed_along_drive) / (limit - taper_start)).clamp(0.0, 1.0)
    }
}

/// Scales longitudinal thrust on left/right non-steerable driven wheels for differential steering.
fn differential_drive_scale(
    local_x: f32,
    steer: f32,
    is_side_non_steerable: bool,
    is_mid_diff_wheel: bool,
) -> f32 {
    if !is_side_non_steerable || steer.abs() <= 1e-4 {
        return 1.0;
    }
    let bias = if is_mid_diff_wheel { 0.65 } else { 0.15 };
    (1.0 - local_x.signum() * steer * bias).clamp(0.2, 1.8)
}

fn sanitize_quat(q: Quat) -> Quat {
    if q.is_finite() && q.length_squared() > 1e-8 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn sanitize_non_neg(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn sanitize_clamped(value: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_motion::{CellCoord, TerrainTile, TerrainTileConfig};

    const DT: f32 = 1.0 / 60.0;

    fn step_vehicle(
        physics: &mut PhysicsEngine,
        rig: &mut VehicleRig,
        input: VehicleInput,
        steps: usize,
    ) {
        for _ in 0..steps {
            rig.step(physics, input, DT);
            physics.step(DT);
        }
    }

    #[test]
    fn offroad_rover_settles_stably_on_flat_floor_with_all_four_wheels_grounded() {
        let mut physics = PhysicsEngine::new();
        let spec = VehicleSpec::offroad_rover();
        let mut rig = VehicleRig::spawn(
            &mut physics,
            spec,
            Vec3::new(0.0, 1.35, 0.0),
            Quat::IDENTITY,
        )
        .expect("offroad rover should spawn");

        step_vehicle(&mut physics, &mut rig, VehicleInput::default(), 180);

        let body = physics
            .body(rig.chassis_body())
            .expect("chassis body should exist");
        assert_eq!(
            rig.grounded_wheel_count(),
            4,
            "all 4 wheels should be grounded"
        );
        assert!(
            body.position.y > 0.75 && body.position.y < 1.20,
            "rover should settle at equilibrium suspension height, got y={}",
            body.position.y
        );
        assert!(
            body.linear_velocity.length() < 0.15,
            "settled rover should have negligible linear velocity, got {:?}",
            body.linear_velocity
        );
        assert!(
            body.angular_velocity.length() < 0.10,
            "settled rover should have negligible angular velocity, got {:?}",
            body.angular_velocity
        );
        let up = body.rotation * Vec3::Y;
        assert!(
            up.y > 0.99,
            "settled rover should remain upright on flat ground, up={up:?}"
        );
        for wheel in rig.wheel_states() {
            assert!(wheel.grounded);
            assert!(
                wheel.compression > 0.15 && wheel.compression < 0.75,
                "expected mid-travel static compression, got {}",
                wheel.compression
            );
            assert!(wheel.contact_normal.y > 0.99);
        }
    }

    #[test]
    fn throttle_accelerates_rover_forward_and_brake_decelerates_it() {
        let mut physics = PhysicsEngine::new();
        let mut rig = VehicleRig::spawn(
            &mut physics,
            VehicleSpec::offroad_rover(),
            Vec3::new(0.0, 1.15, 0.0),
            Quat::IDENTITY,
        )
        .expect("offroad rover should spawn");

        // Let suspension settle first.
        step_vehicle(&mut physics, &mut rig, VehicleInput::default(), 90);
        let start_z = physics.body(rig.chassis_body()).unwrap().position.z;

        // Accelerate forward for 1.5 seconds.
        let accel_input = VehicleInput {
            throttle: 1.0,
            ..Default::default()
        };
        step_vehicle(&mut physics, &mut rig, accel_input, 90);
        let peak_speed = rig.forward_speed(&physics);
        let mid_z = physics.body(rig.chassis_body()).unwrap().position.z;

        assert!(
            peak_speed > 6.0,
            "throttle should accelerate rover strongly forward, got speed={peak_speed}"
        );
        assert!(
            mid_z > start_z + 4.0,
            "rover should travel forward along +Z, start_z={start_z}, mid_z={mid_z}"
        );
        assert!(
            peak_speed <= rig.spec().max_speed + 0.5,
            "speed should respect max_speed, got {peak_speed}"
        );

        // Apply full brake for 1.5 seconds.
        let brake_input = VehicleInput {
            brake: 1.0,
            ..Default::default()
        };
        step_vehicle(&mut physics, &mut rig, brake_input, 90);
        let stopped_speed = rig.forward_speed(&physics);

        assert!(
            stopped_speed.abs() < 0.4,
            "braking should decelerate rover nearly to rest without reversing, got {stopped_speed}"
        );
        assert!(
            stopped_speed < peak_speed * 0.1,
            "speed after braking ({stopped_speed}) should be much lower than peak ({peak_speed})"
        );
    }

    #[test]
    fn steering_turns_rover_yaw_cleanly_while_driving() {
        let mut physics = PhysicsEngine::new();
        let mut rig = VehicleRig::spawn(
            &mut physics,
            VehicleSpec::offroad_rover(),
            Vec3::new(0.0, 1.15, 0.0),
            Quat::IDENTITY,
        )
        .expect("offroad rover should spawn");

        step_vehicle(&mut physics, &mut rig, VehicleInput::default(), 90);

        let drive_left = VehicleInput {
            throttle: 0.75,
            steer: 0.85,
            ..Default::default()
        };
        step_vehicle(&mut physics, &mut rig, drive_left, 120);

        let body = physics.body(rig.chassis_body()).unwrap();
        let forward = body.rotation * Vec3::Z;
        let up = body.rotation * Vec3::Y;
        let yaw = forward.x.atan2(forward.z);

        assert!(
            yaw > 0.35,
            "positive steer while driving should turn rover yaw positively (+X/left), got yaw={yaw} rad, forward={forward:?}"
        );
        assert!(
            body.position.x > 1.0,
            "turning rover should arc toward +X, got pos={:?}",
            body.position
        );
        assert!(
            up.y > 0.90,
            "rover should stay upright without tipping during a turn, up={up:?}"
        );
        assert_eq!(rig.grounded_wheel_count(), 4);
        assert!(
            rig.wheel_states()[0].steer_angle > rig.wheel_states()[1].steer_angle,
            "Ackermann steering should deflect inner left wheel sharper than outer right wheel"
        );
    }

    #[test]
    fn axle_mech_crawler_drives_over_streamed_terrain_chunk_seam() {
        let mut physics = PhysicsEngine::new();
        physics.set_floor_y(None);

        let config = TerrainTileConfig {
            cell_size: 24.0,
            subdivisions: 16,
            height_scale: 3.5,
            frequency: 0.04,
            seed: 42,
            octaves: 3,
        };
        let tile_0 = TerrainTile::generate_procedural(CellCoord::new(0, 0), &config);
        let tile_1 = TerrainTile::generate_procedural(CellCoord::new(1, 0), &config);

        let (verts_0, idx_0) = tile_0.to_triangle_mesh();
        let (verts_1, idx_1) = tile_1.to_triangle_mesh();
        assert!(physics.add_terrain_chunk((0, 0), verts_0, idx_0));
        assert!(physics.add_terrain_chunk((1, 0), verts_1, idx_1));

        let seam_x = config.cell_size;
        let spawn_x = seam_x - 6.0;
        let spawn_z = config.cell_size * 0.5;
        let ground_y = tile_0
            .height_at(spawn_x, spawn_z)
            .expect("spawn point should lie inside tile (0, 0)");

        // Orient chassis local +Z along world +X so throttle drives directly across the (0,0)->(1,0) seam.
        let mut rig = VehicleRig::spawn(
            &mut physics,
            VehicleSpec::axle_mech_crawler(),
            Vec3::new(spawn_x, ground_y + 1.25, spawn_z),
            Quat::from_rotation_y(FRAC_PI_2),
        )
        .expect("axle mech crawler should spawn");

        // Settle onto tile (0, 0).
        step_vehicle(&mut physics, &mut rig, VehicleInput::default(), 90);
        let settled_pos = physics.body(rig.chassis_body()).unwrap().position;
        assert!(
            settled_pos.x < seam_x - 1.0,
            "crawler should start cleanly on tile (0,0) before the seam, x={}",
            settled_pos.x
        );

        // Drive across the seam onto tile (1, 0) while staying inside tile (1, 0)'s XZ bounds.
        let drive = VehicleInput {
            throttle: 0.75,
            ..Default::default()
        };
        let target_x = seam_x + 8.0;
        let mut min_up_y = 1.0_f32;
        let mut max_abs_vy = 0.0_f32;
        let mut crossed_seam = false;
        for _ in 0..240 {
            rig.step(&mut physics, drive, DT);
            physics.step(DT);
            let body = physics.body(rig.chassis_body()).unwrap();
            assert!(body.position.is_finite() && body.linear_velocity.is_finite());
            min_up_y = min_up_y.min((body.rotation * Vec3::Y).y);
            max_abs_vy = max_abs_vy.max(body.linear_velocity.y.abs());
            if body.position.x >= target_x {
                crossed_seam = true;
                break;
            }
        }

        let end_body = physics.body(rig.chassis_body()).unwrap();
        assert!(
            crossed_seam
                && end_body.position.x > seam_x + 4.0
                && end_body.position.x < config.cell_size * 2.0 - 2.0,
            "crawler should drive smoothly across seam x={seam_x} onto tile (1,0), got x={}",
            end_body.position.x
        );
        assert!(
            min_up_y > 0.80,
            "crawler should remain stable without flipping across the seam, min_up_y={min_up_y}"
        );
        assert!(
            max_abs_vy < 4.5,
            "crawler should not snag or launch vertically at the chunk seam, max_abs_vy={max_abs_vy}"
        );
        assert!(
            rig.grounded_wheel_count() >= 3,
            "crawler should stay grounded on tile (1,0), grounded={}",
            rig.grounded_wheel_count()
        );
        let end_ground_y = tile_1
            .height_at(end_body.position.x, end_body.position.z)
            .expect("end position should lie inside tile (1, 0)");
        assert!(
            end_body.position.y > end_ground_y + 0.5 && end_body.position.y < end_ground_y + 2.2,
            "crawler height ({}) should track tile (1,0) surface ({end_ground_y})",
            end_body.position.y
        );
    }

    #[test]
    fn wheel_world_transforms_track_chassis_pose_and_spin_angle() {
        let mut physics = PhysicsEngine::new();
        let mut rig = VehicleRig::spawn(
            &mut physics,
            VehicleSpec::offroad_rover(),
            Vec3::new(0.0, 1.15, 0.0),
            Quat::IDENTITY,
        )
        .expect("offroad rover should spawn");

        step_vehicle(&mut physics, &mut rig, VehicleInput::default(), 90);
        let rest_transforms = rig.wheel_world_transforms(&physics);
        assert_eq!(rest_transforms.len(), 4);
        for (idx, xf) in rest_transforms.iter().enumerate() {
            let expected_y = rig.spec().wheels[idx].wheel_extent;
            assert!(xf.grounded);
            assert!(
                (xf.position.y - expected_y).abs() < 0.03,
                "grounded wheel hub should sit at wheel_extent ({expected_y}) above floor, got {}",
                xf.position.y
            );
        }

        let initial_spin = rig.wheel_states()[0].spin_angle;
        let drive_steer = VehicleInput {
            throttle: 0.8,
            steer: 0.5,
            ..Default::default()
        };
        step_vehicle(&mut physics, &mut rig, drive_steer, 60);

        let body = physics.body(rig.chassis_body()).unwrap();
        let moved_transforms = rig.wheel_world_transforms(&physics);
        assert_eq!(moved_transforms.len(), 4);

        let new_spin = rig.wheel_states()[0].spin_angle;
        assert!(
            new_spin > initial_spin + 2.0,
            "forward driving should advance wheel spin_angle, before={initial_spin}, after={new_spin}"
        );

        let chassis_rot = body.rotation.normalize();
        let chassis_down = -(chassis_rot * Vec3::Y);
        for ((wheel, state), xf) in rig
            .spec()
            .wheels
            .iter()
            .zip(rig.wheel_states().iter())
            .zip(moved_transforms.iter())
        {
            let expected_pos = body.position
                + chassis_rot * wheel.attach_local
                + chassis_down * state.suspension_length;
            let expected_rot = (chassis_rot
                * Quat::from_rotation_y(state.steer_angle)
                * Quat::from_rotation_x(state.spin_angle))
            .normalize();
            assert!(
                (xf.position - expected_pos).length() < 1e-4,
                "wheel transform position should track chassis pose and suspension length"
            );
            assert!(
                xf.rotation.dot(expected_rot).abs() > 0.9999,
                "wheel transform rotation should include chassis, steer, and spin angles"
            );
            assert_eq!(xf.grounded, state.grounded);
        }
    }

    #[test]
    fn vehicle_despawn_removes_chassis_body() {
        let mut physics = PhysicsEngine::new();
        let mut rig = VehicleRig::spawn(
            &mut physics,
            VehicleSpec::offroad_rover(),
            Vec3::new(0.0, 1.15, 0.0),
            Quat::IDENTITY,
        )
        .expect("offroad rover should spawn");

        let chassis_id = rig.chassis_body();
        assert_eq!(physics.body_count(), 1);
        assert!(physics.body(chassis_id).is_some());

        step_vehicle(&mut physics, &mut rig, VehicleInput::default(), 60);
        assert_eq!(rig.grounded_wheel_count(), 4);

        rig.despawn(&mut physics);
        assert_eq!(physics.body_count(), 0);
        assert!(physics.body(chassis_id).is_none());
        assert_eq!(rig.grounded_wheel_count(), 0);
        assert_eq!(rig.forward_speed(&physics), 0.0);
        assert!(rig.wheel_world_transforms(&physics).is_empty());

        // Subsequent step and despawn calls after removal remain safe no-ops.
        rig.step(
            &mut physics,
            VehicleInput {
                throttle: 1.0,
                ..Default::default()
            },
            DT,
        );
        rig.despawn(&mut physics);
        assert_eq!(physics.body_count(), 0);
    }

    #[test]
    fn handbrake_halts_rover_and_locks_wheel_spin() {
        let mut physics = PhysicsEngine::new();
        let mut rig = VehicleRig::spawn(
            &mut physics,
            VehicleSpec::offroad_rover(),
            Vec3::new(0.0, 1.15, 0.0),
            Quat::IDENTITY,
        )
        .expect("offroad rover should spawn");

        step_vehicle(&mut physics, &mut rig, VehicleInput::default(), 60);
        step_vehicle(
            &mut physics,
            &mut rig,
            VehicleInput {
                throttle: 1.0,
                ..Default::default()
            },
            60,
        );
        let speed_before = rig.forward_speed(&physics);
        assert!(speed_before > 3.0);

        let spin_before = rig.wheel_states()[0].spin_angle;
        step_vehicle(
            &mut physics,
            &mut rig,
            VehicleInput {
                throttle: 1.0,
                handbrake: true,
                ..Default::default()
            },
            90,
        );
        let speed_after = rig.forward_speed(&physics);
        let spin_after = rig.wheel_states()[0].spin_angle;

        assert!(
            speed_after.abs() < 0.4,
            "handbrake should halt the rover even while throttle is held, got {speed_after}"
        );
        assert!(
            (spin_after - spin_before).abs() < 1e-5,
            "handbrake should lock grounded wheel spin angle"
        );
    }

    #[test]
    fn spawn_rejects_invalid_vehicle_specs() {
        let mut physics = PhysicsEngine::new();

        let mut empty_wheels = VehicleSpec::offroad_rover();
        empty_wheels.wheels.clear();
        assert!(VehicleRig::spawn(&mut physics, empty_wheels, Vec3::Y, Quat::IDENTITY).is_err());

        let mut zero_mass = VehicleSpec::offroad_rover();
        zero_mass.chassis_mass = 0.0;
        assert!(VehicleRig::spawn(&mut physics, zero_mass, Vec3::Y, Quat::IDENTITY).is_err());

        assert!(VehicleRig::spawn(
            &mut physics,
            VehicleSpec::offroad_rover(),
            Vec3::new(f32::NAN, 1.0, 0.0),
            Quat::IDENTITY
        )
        .is_err());

        assert_eq!(physics.body_count(), 0);
    }

    #[test]
    fn anti_roll_bar_reduces_roll_angle_under_lateral_roll_load() {
        let simulate_peak_roll = |anti_roll_stiffness: f32| -> f32 {
            let mut physics = PhysicsEngine::new();
            let mut spec = VehicleSpec::offroad_rover();
            spec.anti_roll_stiffness = anti_roll_stiffness;
            let mut rig = VehicleRig::spawn(
                &mut physics,
                spec,
                Vec3::new(0.0, 1.15, 0.0),
                Quat::IDENTITY,
            )
            .expect("rover should spawn");
            step_vehicle(&mut physics, &mut rig, VehicleInput::default(), 90);

            // Apply a lateral roll impulse around +Z (rolling the chassis sideways on flat ground).
            physics.apply_torque_impulse(rig.chassis_body(), Vec3::new(0.0, 0.0, 900.0));
            let mut peak_roll = 0.0_f32;
            for _ in 0..90 {
                rig.step(&mut physics, VehicleInput::default(), DT);
                physics.step(DT);
                let up = physics.body(rig.chassis_body()).unwrap().rotation * Vec3::Y;
                peak_roll = peak_roll.max(up.x.abs());
            }
            peak_roll
        };

        let roll_without_arb = simulate_peak_roll(0.0);
        let roll_with_arb = simulate_peak_roll(14_000.0);
        assert!(
            roll_with_arb < roll_without_arb * 0.85,
            "anti-roll bar should significantly reduce chassis roll tilt: with_arb={roll_with_arb}, without_arb={roll_without_arb}"
        );
    }
}
