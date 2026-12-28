//! Engine-owned rigid-body physics facade backed privately by Rapier (`rapier3d`).
//!
//! No Rapier types are exposed in the public API; all transforms and vectors use
//! `rndr_motion::glam` types and opaque generational [`BodyId`] handles.

use std::collections::HashMap;
use std::fmt;

use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::prelude::{
    ActiveHooks, Ball, ColliderBuilder, ColliderHandle, ContactModificationContext, PhysicsHooks,
    PhysicsWorld, QueryFilter, Ray, RigidBodyBuilder, RigidBodyHandle, SharedShape,
};
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::Scene3d;

/// Minimum positive collider extent to avoid degenerate zero-volume shapes.
const MIN_EXTENT: f32 = 1e-4;
/// Default linear friction coefficient for rigid bodies and static floor geometry.
const DEFAULT_FRICTION: f32 = 0.5;
/// Default surface friction for static terrain meshes.
const TERRAIN_FRICTION: f32 = 0.6;
/// Default restitution coefficient (bounciness) for rigid bodies.
const DEFAULT_RESTITUTION: f32 = 0.0;
/// Default gravity acceleration in meters per second squared.
const DEFAULT_GRAVITY: Vec3 = Vec3::new(0.0, -9.81, 0.0);

/// Opaque generational handle identifying a rigid body inside [`PhysicsEngine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BodyId {
    index: u32,
    generation: u32,
}

/// Simulation role of a rigid body in [`PhysicsEngine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyKind {
    /// Fully simulated body affected by gravity, forces, impulses, and contacts.
    Dynamic,
    /// Immovable static body that blocks dynamic bodies without moving.
    Static,
    /// Velocity-driven kinematic body that moves at its programmed velocity and pushes dynamic bodies.
    Kinematic,
}

/// Collision shape attached to a rigid body in [`PhysicsEngine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColliderShape {
    /// Oriented box defined by half-extents along local X, Y, and Z axes.
    Box {
        /// Half-widths `(hx, hy, hz)` along each local axis.
        half_extents: Vec3,
    },
    /// Sphere defined by its radius.
    Sphere {
        /// Radius in world units.
        radius: f32,
    },
    /// Vertical capsule aligned with the local Y axis.
    CapsuleY {
        /// Half-height of the central cylinder segment (excluding hemispherical end caps).
        half_height: f32,
        /// Radius of the cylindrical body and hemispherical end caps.
        radius: f32,
    },
}

/// Creation descriptor for a rigid body inserted into [`PhysicsEngine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyDesc {
    /// Simulation kind (dynamic, static, or kinematic).
    pub kind: BodyKind,
    /// Collision shape attached to the rigid body.
    pub shape: ColliderShape,
    /// Initial world-space center position.
    pub position: Vec3,
    /// Initial world-space unit orientation quaternion.
    pub rotation: Quat,
    /// Initial world-space linear velocity in units per second.
    pub linear_velocity: Vec3,
    /// Initial world-space angular velocity in radians per second.
    pub angular_velocity: Vec3,
    /// Total mass in kilograms (used for [`BodyKind::Dynamic`] bodies).
    pub mass: f32,
    /// Coefficient of restitution (`0.0` = inelastic, `1.0` = perfectly elastic).
    pub restitution: f32,
    /// Surface friction coefficient.
    pub friction: f32,
    /// Whether a dynamic body starts in the sleeping state.
    pub sleeping: bool,
}

impl BodyDesc {
    /// Creates a dynamic box descriptor at `position` with `half_extents` and `mass`.
    pub fn dynamic_box(position: Vec3, half_extents: Vec3, mass: f32) -> Self {
        Self {
            kind: BodyKind::Dynamic,
            shape: ColliderShape::Box { half_extents },
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass,
            restitution: DEFAULT_RESTITUTION,
            friction: DEFAULT_FRICTION,
            sleeping: false,
        }
    }

    /// Creates a static box descriptor at `position` with `half_extents`.
    pub fn static_box(position: Vec3, half_extents: Vec3) -> Self {
        Self {
            kind: BodyKind::Static,
            shape: ColliderShape::Box { half_extents },
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass: 0.0,
            restitution: DEFAULT_RESTITUTION,
            friction: DEFAULT_FRICTION,
            sleeping: false,
        }
    }

    /// Creates a velocity-driven kinematic box descriptor at `position` with `half_extents`.
    pub fn kinematic_box(position: Vec3, half_extents: Vec3) -> Self {
        Self {
            kind: BodyKind::Kinematic,
            shape: ColliderShape::Box { half_extents },
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass: 0.0,
            restitution: DEFAULT_RESTITUTION,
            friction: DEFAULT_FRICTION,
            sleeping: false,
        }
    }

    /// Creates a dynamic sphere descriptor at `position` with `radius` and `mass`.
    pub fn dynamic_sphere(position: Vec3, radius: f32, mass: f32) -> Self {
        Self {
            kind: BodyKind::Dynamic,
            shape: ColliderShape::Sphere { radius },
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass,
            restitution: DEFAULT_RESTITUTION,
            friction: DEFAULT_FRICTION,
            sleeping: false,
        }
    }

    /// Creates a static sphere descriptor at `position` with `radius`.
    pub fn static_sphere(position: Vec3, radius: f32) -> Self {
        Self {
            kind: BodyKind::Static,
            shape: ColliderShape::Sphere { radius },
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass: 0.0,
            restitution: DEFAULT_RESTITUTION,
            friction: DEFAULT_FRICTION,
            sleeping: false,
        }
    }

    /// Creates a dynamic upright Y-axis capsule descriptor at `position`.
    pub fn dynamic_capsule(position: Vec3, half_height: f32, radius: f32, mass: f32) -> Self {
        Self {
            kind: BodyKind::Dynamic,
            shape: ColliderShape::CapsuleY {
                half_height,
                radius,
            },
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass,
            restitution: DEFAULT_RESTITUTION,
            friction: DEFAULT_FRICTION,
            sleeping: false,
        }
    }

    /// Creates a velocity-driven kinematic upright Y-axis capsule descriptor at `position`.
    pub fn kinematic_capsule(position: Vec3, half_height: f32, radius: f32) -> Self {
        Self {
            kind: BodyKind::Kinematic,
            shape: ColliderShape::CapsuleY {
                half_height,
                radius,
            },
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass: 0.0,
            restitution: DEFAULT_RESTITUTION,
            friction: DEFAULT_FRICTION,
            sleeping: false,
        }
    }

    /// Sets the initial world-space orientation quaternion.
    pub fn with_rotation(mut self, rotation: Quat) -> Self {
        self.rotation = rotation;
        self
    }

    /// Sets the initial world-space linear velocity.
    pub fn with_linear_velocity(mut self, velocity: Vec3) -> Self {
        self.linear_velocity = velocity;
        self
    }

    /// Sets the initial world-space angular velocity.
    pub fn with_angular_velocity(mut self, velocity: Vec3) -> Self {
        self.angular_velocity = velocity;
        self
    }

    /// Sets the coefficient of restitution (bounciness).
    pub fn with_restitution(mut self, restitution: f32) -> Self {
        self.restitution = restitution;
        self
    }

    /// Sets the surface friction coefficient.
    pub fn with_friction(mut self, friction: f32) -> Self {
        self.friction = friction;
        self
    }

    /// Configures whether the body starts asleep (applicable to [`BodyKind::Dynamic`]).
    pub fn with_sleeping(mut self, sleeping: bool) -> Self {
        self.sleeping = sleeping;
        self
    }
}

/// Snapshot of a rigid body's current transform, velocity, and sleep status.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyState {
    /// World-space center position.
    pub position: Vec3,
    /// World-space unit orientation quaternion.
    pub rotation: Quat,
    /// World-space linear velocity in units per second.
    pub linear_velocity: Vec3,
    /// World-space angular velocity in radians per second.
    pub angular_velocity: Vec3,
    /// Whether the body is currently sleeping in the solver.
    pub sleeping: bool,
}

/// Result of a raycast or sphere-cast query against [`PhysicsEngine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    /// Handle of the struck rigid body, or `None` when hitting the floor or terrain collider.
    pub body: Option<BodyId>,
    /// World-space point of impact on the struck surface.
    pub point: Vec3,
    /// Outward unit surface normal at [`Self::point`].
    pub normal: Vec3,
    /// Distance traveled along the query direction from the origin to the impact.
    pub distance: f32,
}

struct BodyEntry {
    body: RigidBodyHandle,
    collider: ColliderHandle,
}

struct BodySlot {
    generation: u32,
    entry: Option<BodyEntry>,
}

/// Rigid-body dynamics, contact solver, and spatial ray/sweep query engine.
///
/// Wraps a private Rapier 3D simulation world with an optional flat floor slab
/// (enabled at `y = 0.0` by default) and an optional static terrain triangle mesh.
pub struct PhysicsEngine {
    world: PhysicsWorld,
    floor_y: Option<f32>,
    floor_collider: Option<ColliderHandle>,
    terrain_collider: Option<ColliderHandle>,
    slots: Vec<BodySlot>,
    free_slots: Vec<u32>,
    collider_to_body: HashMap<ColliderHandle, BodyId>,
    live_bodies: usize,
}

impl Default for PhysicsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for PhysicsEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhysicsEngine")
            .field("gravity", &self.gravity())
            .field("floor_y", &self.floor_y)
            .field("has_terrain", &self.terrain_collider.is_some())
            .field("body_count", &self.live_bodies)
            .finish()
    }
}

impl PhysicsEngine {
    /// Creates a new physics engine with standard downward gravity (`-9.81 m/s²`)
    /// and a default flat floor at `y = 0.0`.
    pub fn new() -> Self {
        let mut world = PhysicsWorld::new();
        world.gravity = to_rapier_vec(DEFAULT_GRAVITY);
        let mut engine = Self {
            world,
            floor_y: None,
            floor_collider: None,
            terrain_collider: None,
            slots: Vec::new(),
            free_slots: Vec::new(),
            collider_to_body: HashMap::new(),
            live_bodies: 0,
        };
        engine.set_floor_y(Some(0.0));
        engine
    }

    /// Returns the world-space gravity acceleration vector (`m/s²`).
    pub fn gravity(&self) -> Vec3 {
        from_rapier_vec(self.world.gravity)
    }

    /// Sets the world-space gravity acceleration vector (`m/s²`).
    ///
    /// Non-finite vectors are ignored. Changing gravity wakes sleeping dynamic bodies.
    pub fn set_gravity(&mut self, gravity: Vec3) {
        if !gravity.is_finite() {
            return;
        }
        let next = to_rapier_vec(gravity);
        if self.world.gravity != next {
            self.world.gravity = next;
            self.world.wake_up_all(false);
        }
    }

    /// Returns the height `y` of the flat floor collider, or `None` if disabled.
    pub fn floor_y(&self) -> Option<f32> {
        self.floor_y
    }

    /// Installs, moves, or removes the flat static floor collider at height `floor_y`.
    ///
    /// Pass `None` to disable the flat floor (for example when using terrain with valleys
    /// below `y = 0`). Non-finite values are treated as `None`.
    pub fn set_floor_y(&mut self, floor_y: Option<f32>) {
        let next_y = floor_y.filter(|y| y.is_finite());
        if self.floor_y == next_y && self.floor_collider.is_some() == next_y.is_some() {
            return;
        }
        if let Some(handle) = self.floor_collider.take() {
            self.world.remove_collider(handle);
        }
        self.floor_y = next_y;
        if let Some(y) = next_y {
            let collider = ColliderBuilder::new(SharedShape::halfspace(Vector::Y))
                .translation(Vector::new(0.0, y, 0.0))
                .friction(DEFAULT_FRICTION)
                .restitution(DEFAULT_RESTITUTION);
            let handle = self.world.insert_collider(collider, None);
            self.floor_collider = Some(handle);
            self.sync_collider_aabb(handle);
        }
    }

    /// Installs or replaces a static triangle-mesh terrain collider built from `vertices`
    /// and CCW triangle `indices`.
    ///
    /// Returns `true` if a valid terrain collider was created, or `false` if the mesh was
    /// empty or invalid (in which case any previous terrain collider is removed).
    pub fn set_terrain_trimesh(&mut self, vertices: Vec<Vec3>, indices: Vec<[u32; 3]>) -> bool {
        if let Some(handle) = self.terrain_collider.take() {
            self.world.remove_collider(handle);
        }
        if vertices.len() < 3 || indices.is_empty() {
            return false;
        }
        let rapier_verts: Vec<Vector> = vertices
            .into_iter()
            .map(|v| {
                if v.is_finite() {
                    to_rapier_vec(v)
                } else {
                    Vector::ZERO
                }
            })
            .collect();
        let Ok(builder) = ColliderBuilder::trimesh(rapier_verts, indices) else {
            return false;
        };
        let handle = self.world.insert_collider(
            builder
                .friction(TERRAIN_FRICTION)
                .restitution(DEFAULT_RESTITUTION),
            None,
        );
        self.terrain_collider = Some(handle);
        self.sync_collider_aabb(handle);
        true
    }

    /// Removes any active static terrain collider from the engine.
    pub fn clear_terrain(&mut self) {
        if let Some(handle) = self.terrain_collider.take() {
            self.world.remove_collider(handle);
        }
    }

    /// Returns `true` if a static terrain collider is currently installed.
    pub fn has_terrain(&self) -> bool {
        self.terrain_collider.is_some()
    }

    /// Returns the number of live rigid bodies currently registered in the engine.
    pub fn body_count(&self) -> usize {
        self.live_bodies
    }

    /// Inserts a rigid body described by `desc` and returns its generational [`BodyId`].
    pub fn add_body(&mut self, desc: BodyDesc) -> BodyId {
        let position = sanitize_vec3(desc.position);
        let rotation = sanitize_quat(desc.rotation);
        let linvel = sanitize_vec3(desc.linear_velocity);
        let angvel = sanitize_vec3(desc.angular_velocity);
        let friction = sanitize_non_neg(desc.friction, DEFAULT_FRICTION);
        let restitution = sanitize_non_neg(desc.restitution, DEFAULT_RESTITUTION).min(1.0);

        let mut rb_builder = match desc.kind {
            BodyKind::Dynamic => RigidBodyBuilder::dynamic()
                .ccd_enabled(true)
                .sleeping(desc.sleeping),
            BodyKind::Static => RigidBodyBuilder::fixed(),
            BodyKind::Kinematic => RigidBodyBuilder::kinematic_velocity_based(),
        }
        .pose(to_rapier_pose(position, rotation));

        if desc.kind != BodyKind::Static {
            rb_builder = rb_builder
                .linvel(to_rapier_vec(linvel))
                .angvel(to_rapier_vec(angvel));
        }

        let mut col_builder = match desc.shape {
            ColliderShape::Box { half_extents } => {
                let h = sanitize_vec3(half_extents)
                    .abs()
                    .max(Vec3::splat(MIN_EXTENT));
                ColliderBuilder::cuboid(h.x, h.y, h.z)
            }
            ColliderShape::Sphere { radius } => {
                let r = sanitize_positive(radius, 0.5).max(MIN_EXTENT);
                ColliderBuilder::ball(r)
            }
            ColliderShape::CapsuleY {
                half_height,
                radius,
            } => {
                let hh = sanitize_non_neg(half_height, 0.5);
                let r = sanitize_positive(radius, 0.25).max(MIN_EXTENT);
                ColliderBuilder::capsule_y(hh, r).active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS)
            }
        }
        .friction(friction)
        .restitution(restitution);

        if desc.kind == BodyKind::Dynamic {
            let mass = sanitize_positive(desc.mass, 1.0);
            col_builder = col_builder.mass(mass);
        }

        let (body, collider) = self.world.insert(rb_builder, col_builder);

        let id = if let Some(index) = self.free_slots.pop() {
            let slot = &mut self.slots[index as usize];
            slot.entry = Some(BodyEntry { body, collider });
            BodyId {
                index,
                generation: slot.generation,
            }
        } else {
            let index = self.slots.len() as u32;
            self.slots.push(BodySlot {
                generation: 0,
                entry: Some(BodyEntry { body, collider }),
            });
            BodyId {
                index,
                generation: 0,
            }
        };

        self.collider_to_body.insert(collider, id);
        self.live_bodies += 1;
        self.sync_collider_aabb(collider);
        id
    }

    /// Removes the rigid body identified by `id` along with its collider.
    ///
    /// Returns `true` if a live body was removed, or `false` if `id` was invalid or stale.
    pub fn remove_body(&mut self, id: BodyId) -> bool {
        let Some(slot) = self.slots.get_mut(id.index as usize) else {
            return false;
        };
        if slot.generation != id.generation {
            return false;
        }
        let Some(entry) = slot.entry.take() else {
            return false;
        };

        slot.generation = slot.generation.wrapping_add(1);
        self.free_slots.push(id.index);
        self.collider_to_body.remove(&entry.collider);
        self.world.remove_body(entry.body);
        self.live_bodies = self.live_bodies.saturating_sub(1);
        true
    }

    /// Returns a snapshot of the body's current state, or `None` if `id` is invalid or removed.
    pub fn body(&self, id: BodyId) -> Option<BodyState> {
        let handle = self.resolve_body(id)?;
        let rb = self.world.bodies.get(handle)?;
        Some(BodyState {
            position: from_rapier_vec(rb.translation()),
            rotation: from_rapier_rot(*rb.rotation()),
            linear_velocity: from_rapier_vec(rb.linvel()),
            angular_velocity: from_rapier_vec(rb.angvel()),
            sleeping: rb.is_sleeping(),
        })
    }

    /// Teleports the body identified by `id` to `(position, rotation)`, waking it if dynamic.
    pub fn set_body_pose(&mut self, id: BodyId, position: Vec3, rotation: Quat) -> bool {
        let Some((body, collider)) = self.resolve_entry(id) else {
            return false;
        };
        let pose = to_rapier_pose(sanitize_vec3(position), sanitize_quat(rotation));
        let Some(rb) = self.world.bodies.get_mut(body) else {
            return false;
        };
        rb.set_position(pose, true);
        if let Some(co) = self.world.colliders.get_mut(collider) {
            co.set_position(pose);
        }
        self.sync_collider_aabb(collider);
        true
    }

    /// Sets the linear velocity of the body identified by `id`, waking it up.
    pub fn set_linear_velocity(&mut self, id: BodyId, velocity: Vec3) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        let Some(rb) = self.world.bodies.get_mut(handle) else {
            return false;
        };
        rb.set_linvel(to_rapier_vec(sanitize_vec3(velocity)), true);
        self.world.wake_up(handle, true);
        true
    }

    /// Sets the angular velocity (radians/s) of the body identified by `id`, waking it up.
    pub fn set_angular_velocity(&mut self, id: BodyId, velocity: Vec3) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        let Some(rb) = self.world.bodies.get_mut(handle) else {
            return false;
        };
        rb.set_angvel(to_rapier_vec(sanitize_vec3(velocity)), true);
        self.world.wake_up(handle, true);
        true
    }

    /// Applies an instantaneous linear impulse (`N·s`) at the center of mass of `id`.
    pub fn apply_impulse(&mut self, id: BodyId, impulse: Vec3) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        let Some(rb) = self.world.bodies.get_mut(handle) else {
            return false;
        };
        rb.apply_impulse(to_rapier_vec(sanitize_vec3(impulse)), true);
        self.world.wake_up(handle, true);
        true
    }

    /// Applies an instantaneous impulse (`N·s`) at `world_point`, inducing both linear and angular velocity.
    pub fn apply_impulse_at_point(&mut self, id: BodyId, impulse: Vec3, world_point: Vec3) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        let Some(rb) = self.world.bodies.get_mut(handle) else {
            return false;
        };
        rb.apply_impulse_at_point(
            to_rapier_vec(sanitize_vec3(impulse)),
            to_rapier_vec(sanitize_vec3(world_point)),
            true,
        );
        self.world.wake_up(handle, true);
        true
    }

    /// Applies an instantaneous angular impulse (`N·m·s`) to the body identified by `id`.
    pub fn apply_torque_impulse(&mut self, id: BodyId, torque_impulse: Vec3) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        let Some(rb) = self.world.bodies.get_mut(handle) else {
            return false;
        };
        rb.apply_torque_impulse(to_rapier_vec(sanitize_vec3(torque_impulse)), true);
        self.world.wake_up(handle, true);
        true
    }

    /// Adds a continuous force (`N`) at the center of mass of `id` for the next step.
    pub fn add_force(&mut self, id: BodyId, force: Vec3) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        let Some(rb) = self.world.bodies.get_mut(handle) else {
            return false;
        };
        rb.add_force(to_rapier_vec(sanitize_vec3(force)), true);
        self.world.wake_up(handle, true);
        true
    }

    /// Adds a continuous force (`N`) at `world_point` on `id` for the next step.
    pub fn add_force_at_point(&mut self, id: BodyId, force: Vec3, world_point: Vec3) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        let Some(rb) = self.world.bodies.get_mut(handle) else {
            return false;
        };
        rb.add_force_at_point(
            to_rapier_vec(sanitize_vec3(force)),
            to_rapier_vec(sanitize_vec3(world_point)),
            true,
        );
        self.world.wake_up(handle, true);
        true
    }

    /// Wakes a sleeping body identified by `id`.
    pub fn wake_body(&mut self, id: BodyId) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        self.world.wake_up(handle, true);
        true
    }

    /// Marks a dynamic body as eligible to sleep immediately by zeroing its motion and
    /// saturating its sleep timer so Rapier puts its island to sleep cleanly on the next step.
    pub fn sleep_body(&mut self, id: BodyId) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        let Some(rb) = self.world.bodies.get_mut(handle) else {
            return false;
        };
        rb.set_linvel(Vector::ZERO, false);
        rb.set_angvel(Vector::ZERO, false);
        let threshold = rb.activation().time_until_sleep;
        rb.activation_mut().time_since_can_sleep = threshold;
        true
    }

    /// Advances the Rapier simulation by a single step of `dt` seconds.
    ///
    /// Non-finite or non-positive `dt` values are ignored.
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.world.integration_parameters.dt = dt;
        self.world.step_with_events(&CapsuleContactHooks, &());
    }

    /// Casts a ray from `origin` along `direction` up to `max_dist` against all rigid bodies,
    /// the static floor (when enabled), and the static terrain mesh (when installed).
    ///
    /// Hits on the floor or terrain report [`RayHit::body`] as `None`.
    pub fn raycast(&self, origin: Vec3, direction: Vec3, max_dist: f32) -> Option<RayHit> {
        if !origin.is_finite() || !direction.is_finite() || !max_dist.is_finite() || max_dist <= 0.0
        {
            return None;
        }
        let dir_len = direction.length();
        if dir_len <= 1e-8 {
            return None;
        }
        let dir = direction / dir_len;
        let ray = Ray::new(to_rapier_vec(origin), to_rapier_vec(dir));
        let (co_handle, hit) =
            self.world
                .cast_ray_and_get_normal(&ray, max_dist, true, QueryFilter::default())?;
        let point = from_rapier_vec(ray.point_at(hit.time_of_impact));
        let normal = from_rapier_vec(hit.normal).normalize_or_zero();
        let body = self.collider_to_body.get(&co_handle).copied();
        Some(RayHit {
            body,
            point,
            normal,
            distance: hit.time_of_impact,
        })
    }

    /// Sweeps a sphere of `radius` starting at `origin` along `direction` up to `max_dist`
    /// against all rigid bodies, the static floor (when enabled), and the static terrain mesh.
    ///
    /// Hits on the floor or terrain report [`RayHit::body`] as `None`.
    pub fn sphere_cast(
        &self,
        origin: Vec3,
        radius: f32,
        direction: Vec3,
        max_dist: f32,
    ) -> Option<RayHit> {
        if !origin.is_finite()
            || !direction.is_finite()
            || !radius.is_finite()
            || radius <= 0.0
            || !max_dist.is_finite()
            || max_dist <= 0.0
        {
            return None;
        }
        let dir_len = direction.length();
        if dir_len <= 1e-8 {
            return None;
        }
        let dir = direction / dir_len;
        let shape = Ball::new(radius);
        let start_pose = Pose::from_parts(to_rapier_vec(origin), Rotation::IDENTITY);
        let options = ShapeCastOptions::with_max_time_of_impact(max_dist);
        let (co_handle, hit) = self.world.cast_shape(
            &start_pose,
            to_rapier_vec(dir),
            &shape,
            options,
            QueryFilter::default(),
        )?;
        let point = from_rapier_vec(hit.witness1);
        let normal = from_rapier_vec(hit.normal1).normalize_or_zero();
        let body = self.collider_to_body.get(&co_handle).copied();
        Some(RayHit {
            body,
            point,
            normal,
            distance: hit.time_of_impact,
        })
    }

    /// Copies rigid-body positions and rotations to their linked visual cubes in `scene`.
    pub fn sync_to_scene(&self, scene: &mut Scene3d, links: &[(BodyId, usize)]) {
        for &(body_id, cube_idx) in links {
            if let (Some(state), Some(cube)) = (self.body(body_id), scene.cubes.get_mut(cube_idx)) {
                cube.position = state.position;
                cube.rotation = state.rotation;
            }
        }
    }

    fn resolve_body(&self, id: BodyId) -> Option<RigidBodyHandle> {
        self.resolve_entry(id).map(|(body, _)| body)
    }

    fn resolve_entry(&self, id: BodyId) -> Option<(RigidBodyHandle, ColliderHandle)> {
        let slot = self.slots.get(id.index as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.entry
            .as_ref()
            .map(|entry| (entry.body, entry.collider))
    }

    /// Immediately inserts or updates `handle`'s AABB in Rapier's broad-phase BVH so ray/shape
    /// queries see freshly inserted or teleported colliders without stepping islands or waking
    /// sleeping bodies.
    fn sync_collider_aabb(&mut self, handle: ColliderHandle) {
        if let Some(co) = self.world.colliders.get(handle) {
            let aabb = co.compute_aabb();
            if aabb.mins.is_finite() && aabb.maxs.is_finite() {
                self.world
                    .broad_phase
                    .set_aabb(&self.world.integration_parameters, handle, aabb);
            }
        }
    }
}

/// Centers 3D parallel capsule-capsule contacts at the midpoint of the overlapping segment
/// interval. Parry3D's 3D capsule-capsule narrow phase returns a single endpoint of parallel
/// segments (`seg.a`), which otherwise injects spurious off-center torque on head-on collisions.
struct CapsuleContactHooks;

impl PhysicsHooks for CapsuleContactHooks {
    fn modify_solver_contacts(&self, context: &mut ContactModificationContext) {
        let (Some(co1), Some(co2)) = (
            context.colliders.get(context.collider1),
            context.colliders.get(context.collider2),
        ) else {
            return;
        };
        let (Some(cap1), Some(cap2)) = (co1.shape().as_capsule(), co2.shape().as_capsule()) else {
            return;
        };
        let Some(rigid) = context.rigid_mut() else {
            return;
        };
        if rigid.solver_contacts.len() != 1 {
            return;
        }

        let pos1 = co1.position();
        let pos2 = co2.position();
        let a1 = pos1 * cap1.segment.a;
        let b1 = pos1 * cap1.segment.b;
        let a2 = pos2 * cap2.segment.a;
        let b2 = pos2 * cap2.segment.b;

        let seg1 = b1 - a1;
        let seg2 = b2 - a2;
        let len1 = seg1.length();
        let len2 = seg2.length();
        if len1 <= 1e-5 || len2 <= 1e-5 {
            return;
        }
        let dir1 = seg1 / len1;
        let dir2 = seg2 / len2;

        // Match Parry2D's parallel-capsule manifold thresholds (cos(pi/8), sin(pi/8)).
        const COS_FRAC_PI_8: f32 = 0.923_879_5;
        const SIN_FRAC_PI_8: f32 = 0.382_683_43;
        let normal = *rigid.normal;
        if dir1.dot(dir2).abs() < COS_FRAC_PI_8 || dir1.dot(normal).abs() >= SIN_FRAC_PI_8 {
            return;
        }

        // Clip capsule 2's segment projection onto capsule 1's axis interval [0, len1].
        let s_a2 = (a2 - a1).dot(dir1);
        let s_b2 = (b2 - a1).dot(dir1);
        let overlap_lo = s_a2.min(s_b2).max(0.0);
        let overlap_hi = s_a2.max(s_b2).min(len1);
        if overlap_hi - overlap_lo <= 1e-4 {
            return;
        }

        let mid_s1 = 0.5 * (overlap_lo + overlap_hi);
        let p1 = a1 + dir1 * mid_s1;
        let s2 = (p1 - a2).dot(dir2).clamp(0.0, len2);
        let p2 = a2 + dir2 * s2;

        let sc = &mut rigid.solver_contacts[0];
        sc.anchor1 = p1 + normal * cap1.radius;
        sc.anchor2 = p2 - normal * cap2.radius;
        sc.dist = (p2 - p1).dot(normal) - cap1.radius - cap2.radius;
    }
}

#[inline]
fn to_rapier_vec(v: Vec3) -> Vector {
    Vector::from_array(v.to_array())
}

#[inline]
fn from_rapier_vec(v: Vector) -> Vec3 {
    Vec3::from_array(v.to_array())
}

#[inline]
fn to_rapier_rot(q: Quat) -> Rotation {
    Rotation::from_array(sanitize_quat(q).to_array())
}

#[inline]
fn from_rapier_rot(r: Rotation) -> Quat {
    let q = Quat::from_array(r.to_array());
    if q.is_finite() && q.length_squared() > 1e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

#[inline]
fn to_rapier_pose(position: Vec3, rotation: Quat) -> Pose {
    Pose::from_parts(to_rapier_vec(position), to_rapier_rot(rotation))
}

#[inline]
fn sanitize_vec3(v: Vec3) -> Vec3 {
    if v.is_finite() {
        v
    } else {
        Vec3::ZERO
    }
}

#[inline]
fn sanitize_quat(q: Quat) -> Quat {
    let len_sq = q.length_squared();
    if len_sq.is_finite() && len_sq > 1e-12 {
        q / len_sq.sqrt()
    } else {
        Quat::IDENTITY
    }
}

#[inline]
fn sanitize_non_neg(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        fallback
    }
}

#[inline]
fn sanitize_positive(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}
