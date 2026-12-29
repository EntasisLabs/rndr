//! Engine-owned rigid-body physics facade backed privately by Rapier (`rapier3d`).
//!
//! No Rapier types are exposed in the public API; all transforms and vectors use
//! `rndr_motion::glam` types and opaque generational [`BodyId`] and [`JointId`] handles.

use std::collections::{HashMap, HashSet};
use std::fmt;

use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::prelude::{
    ActiveCollisionTypes, ActiveHooks, Ball, ColliderBuilder, ColliderHandle,
    ContactModificationContext, FixedJointBuilder, GenericJoint, Group, ImpulseJointHandle,
    InteractionGroups, InteractionTestMode, JointAxis, PhysicsHooks, PhysicsWorld,
    PrismaticJointBuilder, QueryFilter, Ray, RevoluteJointBuilder, RigidBodyBuilder,
    RigidBodyHandle, RigidBodyType, SharedShape, SphericalJointBuilder, SpringJointBuilder,
};
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::Scene3d;

/// Minimum positive collider extent to avoid degenerate zero-volume shapes.
const MIN_EXTENT: f32 = 1e-4;
/// Fallback extent for non-positive radial shape inputs.
const DEFAULT_SHAPE_EXTENT: f32 = 0.5;
/// Fallback half-height for non-positive vertical shape inputs.
const DEFAULT_HALF_HEIGHT: f32 = 0.5;
/// Fallback radial extent for non-positive capsule inputs.
const DEFAULT_CAPSULE_EXTENT: f32 = 0.25;
/// Default linear friction coefficient for rigid bodies and static floor geometry.
const DEFAULT_FRICTION: f32 = 0.5;
/// Default surface friction for static terrain meshes.
const TERRAIN_FRICTION: f32 = 0.6;
/// Default restitution coefficient (bounciness) for rigid bodies.
const DEFAULT_RESTITUTION: f32 = 0.0;
/// Default gravity acceleration in meters per second squared.
const DEFAULT_GRAVITY: Vec3 = Vec3::new(0.0, -9.81, 0.0);

/// Bitmask collision layer membership and interaction filter for a rigid body or collider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CollisionGroup {
    /// Bitmask of collision layers this collider belongs to.
    pub memberships: u32,
    /// Bitmask of collision layers this collider can collide or trigger with.
    pub filters: u32,
}

impl CollisionGroup {
    /// Collision layer bit for static geometry, flat floors, and streamed terrain chunks.
    pub const LAYER_STATIC: u32 = 1 << 0;
    /// Collision layer bit for dynamic rigid bodies.
    pub const LAYER_DYNAMIC: u32 = 1 << 1;
    /// Collision layer bit for player bodies.
    pub const LAYER_PLAYER: u32 = 1 << 2;
    /// Collision layer bit for articulated ragdoll bodies.
    pub const LAYER_RAGDOLL: u32 = 1 << 3;
    /// Collision layer bit for vehicle chassis and parts.
    pub const LAYER_VEHICLE: u32 = 1 << 4;
    /// Collision layer bit for debris fragments.
    pub const LAYER_DEBRIS: u32 = 1 << 5;
    /// Collision layer bit for sensor trigger volumes.
    pub const LAYER_SENSOR: u32 = 1 << 6;

    /// Group that belongs to every layer and interacts with every layer.
    pub const ALL: Self = Self {
        memberships: u32::MAX,
        filters: u32::MAX,
    };

    /// Creates a collision group with explicit layer `memberships` and interaction `filters`.
    pub const fn new(memberships: u32, filters: u32) -> Self {
        Self {
            memberships,
            filters,
        }
    }

    /// Returns `true` when both groups mutually allow interaction.
    pub const fn matches(self, other: Self) -> bool {
        (self.memberships & other.filters) != 0 && (other.memberships & self.filters) != 0
    }
}

impl Default for CollisionGroup {
    fn default() -> Self {
        Self::ALL
    }
}

/// Opaque generational handle identifying a rigid body inside [`PhysicsEngine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BodyId {
    index: u32,
    generation: u32,
}

/// Opaque generational handle identifying a joint constraint inside [`PhysicsEngine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JointId {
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
#[derive(Clone, Debug, PartialEq)]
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
    /// Vertical cylinder aligned with the local Y axis.
    Cylinder {
        /// Half-height of the cylinder along local Y.
        half_height: f32,
        /// Radius of the circular cross-section.
        radius: f32,
    },
    /// Vertical cone aligned with the local Y axis.
    Cone {
        /// Half-height of the cone along local Y.
        half_height: f32,
        /// Radius of the circular base.
        radius: f32,
    },
    /// Convex hull enclosing a 3D point cloud (falls back to a bounding box for degenerate inputs).
    ConvexHull {
        /// Local-space sample points used to compute the convex polyhedron.
        points: Vec<Vec3>,
    },
    /// Arbitrary static or kinematic triangle mesh (falls back to a bounding box for degenerate inputs).
    TriMesh {
        /// Local-space vertex positions.
        vertices: Vec<Vec3>,
        /// Counter-clockwise triangle vertex indices.
        indices: Vec<[u32; 3]>,
    },
    /// Composite collision shape assembled from positioned and rotated child shapes.
    Compound {
        /// Child `(local_position, local_rotation, shape)` parts.
        parts: Vec<(Vec3, Quat, ColliderShape)>,
    },
}

/// Creation descriptor for a rigid body inserted into [`PhysicsEngine`].
#[derive(Clone, Debug, PartialEq)]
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
    /// Collision layer membership and interaction filter mask.
    pub collision_group: CollisionGroup,
    /// Whether the collider acts as a non-solid trigger sensor volume.
    pub is_sensor: bool,
    /// Linear velocity damping factor applied each step (`>= 0.0`).
    pub linear_damping: f32,
    /// Angular velocity damping factor applied each step (`>= 0.0`).
    pub angular_damping: f32,
    /// Whether continuous collision detection (CCD) is enabled for fast motion.
    pub ccd_enabled: bool,
}

impl BodyDesc {
    fn from_kind_and_shape(
        kind: BodyKind,
        shape: ColliderShape,
        position: Vec3,
        mass: f32,
    ) -> Self {
        Self {
            kind,
            shape,
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass,
            restitution: DEFAULT_RESTITUTION,
            friction: DEFAULT_FRICTION,
            sleeping: false,
            collision_group: CollisionGroup::ALL,
            is_sensor: false,
            linear_damping: 0.0,
            angular_damping: 0.0,
            ccd_enabled: kind == BodyKind::Dynamic,
        }
    }

    /// Creates a dynamic box descriptor at `position` with `half_extents` and `mass`.
    pub fn dynamic_box(position: Vec3, half_extents: Vec3, mass: f32) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Dynamic,
            ColliderShape::Box { half_extents },
            position,
            mass,
        )
    }

    /// Creates a static box descriptor at `position` with `half_extents`.
    pub fn static_box(position: Vec3, half_extents: Vec3) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Static,
            ColliderShape::Box { half_extents },
            position,
            0.0,
        )
    }

    /// Creates a velocity-driven kinematic box descriptor at `position` with `half_extents`.
    pub fn kinematic_box(position: Vec3, half_extents: Vec3) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Kinematic,
            ColliderShape::Box { half_extents },
            position,
            0.0,
        )
    }

    /// Creates a dynamic sphere descriptor at `position` with `radius` and `mass`.
    pub fn dynamic_sphere(position: Vec3, radius: f32, mass: f32) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Dynamic,
            ColliderShape::Sphere { radius },
            position,
            mass,
        )
    }

    /// Creates a static sphere descriptor at `position` with `radius`.
    pub fn static_sphere(position: Vec3, radius: f32) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Static,
            ColliderShape::Sphere { radius },
            position,
            0.0,
        )
    }

    /// Creates a dynamic upright Y-axis capsule descriptor at `position`.
    pub fn dynamic_capsule(position: Vec3, half_height: f32, radius: f32, mass: f32) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Dynamic,
            ColliderShape::CapsuleY {
                half_height,
                radius,
            },
            position,
            mass,
        )
    }

    /// Creates a velocity-driven kinematic upright Y-axis capsule descriptor at `position`.
    pub fn kinematic_capsule(position: Vec3, half_height: f32, radius: f32) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Kinematic,
            ColliderShape::CapsuleY {
                half_height,
                radius,
            },
            position,
            0.0,
        )
    }

    /// Creates a dynamic upright Y-axis cylinder descriptor at `position`.
    pub fn dynamic_cylinder(position: Vec3, half_height: f32, radius: f32, mass: f32) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Dynamic,
            ColliderShape::Cylinder {
                half_height,
                radius,
            },
            position,
            mass,
        )
    }

    /// Creates a dynamic upright Y-axis cone descriptor at `position`.
    pub fn dynamic_cone(position: Vec3, half_height: f32, radius: f32, mass: f32) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Dynamic,
            ColliderShape::Cone {
                half_height,
                radius,
            },
            position,
            mass,
        )
    }

    /// Creates a dynamic convex-hull descriptor at `position` enclosing `points`.
    pub fn dynamic_convex_hull(position: Vec3, points: Vec<Vec3>, mass: f32) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Dynamic,
            ColliderShape::ConvexHull { points },
            position,
            mass,
        )
    }

    /// Creates a static triangle-mesh descriptor at `position` from `vertices` and `indices`.
    pub fn static_trimesh(position: Vec3, vertices: Vec<Vec3>, indices: Vec<[u32; 3]>) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Static,
            ColliderShape::TriMesh { vertices, indices },
            position,
            0.0,
        )
    }

    /// Creates a dynamic compound-shape descriptor at `position` from positioned child `parts`.
    pub fn dynamic_compound(
        position: Vec3,
        parts: Vec<(Vec3, Quat, ColliderShape)>,
        mass: f32,
    ) -> Self {
        Self::from_kind_and_shape(
            BodyKind::Dynamic,
            ColliderShape::Compound { parts },
            position,
            mass,
        )
    }

    /// Creates a static box sensor trigger volume at `position` with `half_extents`.
    pub fn sensor_box(position: Vec3, half_extents: Vec3) -> Self {
        Self::static_box(position, half_extents)
            .with_sensor(true)
            .with_collision_group(CollisionGroup::new(CollisionGroup::LAYER_SENSOR, u32::MAX))
    }

    /// Creates a static sphere sensor trigger volume at `position` with `radius`.
    pub fn sensor_sphere(position: Vec3, radius: f32) -> Self {
        Self::static_sphere(position, radius)
            .with_sensor(true)
            .with_collision_group(CollisionGroup::new(CollisionGroup::LAYER_SENSOR, u32::MAX))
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

    /// Sets the collision layer membership and interaction filter mask.
    pub fn with_collision_group(mut self, collision_group: CollisionGroup) -> Self {
        self.collision_group = collision_group;
        self
    }

    /// Configures whether this body's collider acts as a non-solid trigger sensor.
    pub fn with_sensor(mut self, is_sensor: bool) -> Self {
        self.is_sensor = is_sensor;
        self
    }

    /// Sets linear and angular velocity damping factors (`>= 0.0`).
    pub fn with_damping(mut self, linear: f32, angular: f32) -> Self {
        self.linear_damping = linear;
        self.angular_damping = angular;
        self
    }

    /// Enables or disables continuous collision detection (CCD) on this body.
    pub fn with_ccd(mut self, ccd_enabled: bool) -> Self {
        self.ccd_enabled = ccd_enabled;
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

/// Active physical contact recorded during the most recent [`PhysicsEngine::step`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactEvent {
    /// Primary registered rigid body participating in the contact.
    pub body_a: BodyId,
    /// Secondary registered rigid body, or `None` when contacting the static floor or terrain.
    pub body_b: Option<BodyId>,
    /// Representative world-space contact point on the colliding surface.
    pub point: Vec3,
    /// Unit contact normal pointing from `body_a` toward `body_b` (or world geometry).
    pub normal: Vec3,
    /// Total normal impulse magnitude (`N·s`) resolved for this contact pair during the step.
    pub impulse: f32,
}

/// Sensor overlap transition recorded during the most recent [`PhysicsEngine::step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TriggerEvent {
    /// Sensor rigid body whose trigger volume experienced an overlap transition.
    pub sensor: BodyId,
    /// Other rigid body that entered or exited the sensor volume.
    pub other: BodyId,
    /// `true` when `other` entered `sensor` on this step; `false` when it exited.
    pub entered: bool,
}

/// Motor parameters driving a powered joint degree of freedom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointMotor {
    /// Target joint coordinate (radians for revolute joints, meters for prismatic joints).
    pub target_position: f32,
    /// Target joint rate (radians/s for revolute joints, meters/s for prismatic joints).
    pub target_velocity: f32,
    /// Proportional stiffness driving the joint toward [`Self::target_position`].
    pub stiffness: f32,
    /// Velocity damping driving the joint toward [`Self::target_velocity`].
    pub damping: f32,
    /// Maximum torque (`N·m`) or force (`N`) the motor is permitted to apply.
    pub max_force: f32,
}

/// Constraint configuration linking two rigid bodies in [`PhysicsEngine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JointKind {
    /// Rigidly locks all relative translation and rotation between two local frames.
    Fixed {
        /// Anchor point in body A's local space.
        anchor_a: Vec3,
        /// Reference frame orientation in body A's local space.
        frame_a: Quat,
        /// Anchor point in body B's local space.
        anchor_b: Vec3,
        /// Reference frame orientation in body B's local space.
        frame_b: Quat,
    },
    /// Hinge joint allowing relative rotation about a single axis.
    Revolute {
        /// Hinge anchor in body A's local space.
        anchor_a: Vec3,
        /// Hinge anchor in body B's local space.
        anchor_b: Vec3,
        /// Hinge rotation axis in local space.
        axis: Vec3,
        /// Optional `[min, max]` angular limits in radians.
        limits: Option<[f32; 2]>,
        /// Optional powered hinge motor.
        motor: Option<JointMotor>,
    },
    /// Ball-and-socket joint locking relative translation while allowing 3D rotation.
    Spherical {
        /// Socket anchor in body A's local space.
        anchor_a: Vec3,
        /// Ball anchor in body B's local space.
        anchor_b: Vec3,
        /// Optional symmetric angular swing limit in radians applied around all rotation axes.
        swing_limit: Option<f32>,
    },
    /// Slider joint allowing relative translation along a single axis.
    Prismatic {
        /// Anchor point in body A's local space.
        anchor_a: Vec3,
        /// Anchor point in body B's local space.
        anchor_b: Vec3,
        /// Slide axis in local space.
        axis: Vec3,
        /// Optional `[min, max]` linear travel limits in meters.
        limits: Option<[f32; 2]>,
        /// Optional powered linear motor.
        motor: Option<JointMotor>,
    },
    /// Spring-damper constraint attracting two anchor points toward `rest_length`.
    Spring {
        /// Anchor point in body A's local space.
        anchor_a: Vec3,
        /// Anchor point in body B's local space.
        anchor_b: Vec3,
        /// Rest separation distance in meters.
        rest_length: f32,
        /// Spring stiffness coefficient (`N/m`).
        stiffness: f32,
        /// Velocity damping coefficient (`N·s/m`).
        damping: f32,
    },
}

struct BodyEntry {
    body: RigidBodyHandle,
    collider: ColliderHandle,
}

struct BodySlot {
    generation: u32,
    entry: Option<BodyEntry>,
}

struct JointEntry {
    handle: ImpulseJointHandle,
    body_a: BodyId,
    body_b: BodyId,
    motor_axis: Option<JointAxis>,
}

struct JointSlot {
    generation: u32,
    entry: Option<JointEntry>,
}

/// Rigid-body dynamics, contact solver, joint constraint, and spatial ray/sweep query engine.
///
/// Wraps a private Rapier 3D simulation world with an optional flat floor slab
/// (enabled at `y = 0.0` by default), an optional static terrain triangle mesh,
/// multi-tile streamed terrain chunk colliders, articulated joints, collision layers,
/// and per-step contact and sensor trigger event streams.
pub struct PhysicsEngine {
    world: PhysicsWorld,
    floor_y: Option<f32>,
    floor_collider: Option<ColliderHandle>,
    terrain_collider: Option<ColliderHandle>,
    terrain_chunks: HashMap<(i32, i32), ColliderHandle>,
    slots: Vec<BodySlot>,
    free_slots: Vec<u32>,
    collider_to_body: HashMap<ColliderHandle, BodyId>,
    live_bodies: usize,
    joint_slots: Vec<JointSlot>,
    free_joint_slots: Vec<u32>,
    live_joints: usize,
    contact_events: Vec<ContactEvent>,
    trigger_events: Vec<TriggerEvent>,
    active_sensor_pairs: HashSet<(BodyId, BodyId)>,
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
            .field("terrain_chunk_count", &self.terrain_chunks.len())
            .field("body_count", &self.live_bodies)
            .field("joint_count", &self.live_joints)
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
            terrain_chunks: HashMap::new(),
            slots: Vec::new(),
            free_slots: Vec::new(),
            collider_to_body: HashMap::new(),
            live_bodies: 0,
            joint_slots: Vec::new(),
            free_joint_slots: Vec::new(),
            live_joints: 0,
            contact_events: Vec::new(),
            trigger_events: Vec::new(),
            active_sensor_pairs: HashSet::new(),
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
            self.wake_touching_bodies(handle);
            self.world.remove_collider(handle);
        }
        self.floor_y = next_y;
        if let Some(y) = next_y {
            let collider = ColliderBuilder::new(SharedShape::halfspace(Vector::Y))
                .translation(Vector::new(0.0, y, 0.0))
                .friction(DEFAULT_FRICTION)
                .restitution(DEFAULT_RESTITUTION)
                .collision_groups(static_world_groups());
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
            self.wake_touching_bodies(handle);
            self.world.remove_collider(handle);
        }
        let Some(builder) = build_terrain_collider_builder(vertices, indices) else {
            return false;
        };
        let handle = self.world.insert_collider(builder, None);
        self.terrain_collider = Some(handle);
        self.sync_collider_aabb(handle);
        true
    }

    /// Removes any active static terrain collider from the engine.
    pub fn clear_terrain(&mut self) {
        if let Some(handle) = self.terrain_collider.take() {
            self.wake_touching_bodies(handle);
            self.world.remove_collider(handle);
        }
    }

    /// Returns `true` if a static terrain collider is currently installed.
    pub fn has_terrain(&self) -> bool {
        self.terrain_collider.is_some()
    }

    /// Installs or replaces a streamed static terrain chunk collider at `chunk_key`.
    ///
    /// The chunk collider is tagged with `CollisionGroup::new(LAYER_STATIC, u32::MAX)`.
    /// Returns `true` if a valid chunk collider was created, or `false` if the mesh was
    /// empty or invalid (any previous chunk at `chunk_key` is still removed).
    pub fn add_terrain_chunk(
        &mut self,
        chunk_key: (i32, i32),
        vertices: Vec<Vec3>,
        indices: Vec<[u32; 3]>,
    ) -> bool {
        if let Some(existing) = self.terrain_chunks.remove(&chunk_key) {
            self.wake_touching_bodies(existing);
            self.world.remove_collider(existing);
        }
        let Some(builder) = build_terrain_collider_builder(vertices, indices) else {
            return false;
        };
        let handle = self.world.insert_collider(builder, None);
        self.terrain_chunks.insert(chunk_key, handle);
        self.sync_collider_aabb(handle);
        true
    }

    /// Removes the streamed static terrain chunk collider at `chunk_key`, waking bodies
    /// that were resting on it. Returns `true` if a chunk was present and removed.
    pub fn remove_terrain_chunk(&mut self, chunk_key: (i32, i32)) -> bool {
        let Some(handle) = self.terrain_chunks.remove(&chunk_key) else {
            return false;
        };
        self.wake_touching_bodies(handle);
        self.world.remove_collider(handle);
        true
    }

    /// Returns `true` if a streamed terrain chunk collider is currently mounted at `chunk_key`.
    pub fn has_terrain_chunk(&self, chunk_key: (i32, i32)) -> bool {
        self.terrain_chunks.contains_key(&chunk_key)
    }

    /// Returns the number of currently mounted streamed terrain chunk colliders.
    pub fn terrain_chunk_count(&self) -> usize {
        self.terrain_chunks.len()
    }

    /// Removes all currently mounted streamed terrain chunk colliders.
    pub fn clear_terrain_chunks(&mut self) {
        let handles: Vec<ColliderHandle> = self.terrain_chunks.drain().map(|(_, h)| h).collect();
        for handle in handles {
            self.wake_touching_bodies(handle);
            self.world.remove_collider(handle);
        }
    }

    /// Returns the number of live rigid bodies currently registered in the engine.
    pub fn body_count(&self) -> usize {
        self.live_bodies
    }

    /// Returns the number of active joints currently registered in the engine.
    pub fn joint_count(&self) -> usize {
        self.live_joints
    }

    /// Returns the active contacts reported during the most recent [`Self::step`].
    pub fn contact_events(&self) -> &[ContactEvent] {
        &self.contact_events
    }

    /// Returns the sensor enter/exit transitions reported during the most recent [`Self::step`].
    pub fn trigger_events(&self) -> &[TriggerEvent] {
        &self.trigger_events
    }

    /// Inserts a rigid body described by `desc` and returns its generational [`BodyId`].
    pub fn add_body(&mut self, desc: BodyDesc) -> BodyId {
        let position = sanitize_vec3(desc.position);
        let rotation = sanitize_quat(desc.rotation);
        let linvel = sanitize_vec3(desc.linear_velocity);
        let angvel = sanitize_vec3(desc.angular_velocity);
        let friction = sanitize_non_neg(desc.friction, DEFAULT_FRICTION);
        let restitution = sanitize_non_neg(desc.restitution, DEFAULT_RESTITUTION).min(1.0);
        let linear_damping = sanitize_non_neg(desc.linear_damping, 0.0);
        let angular_damping = sanitize_non_neg(desc.angular_damping, 0.0);

        let mut rb_builder = match desc.kind {
            BodyKind::Dynamic => RigidBodyBuilder::dynamic()
                .ccd_enabled(desc.ccd_enabled)
                .sleeping(desc.sleeping),
            BodyKind::Static => RigidBodyBuilder::fixed(),
            BodyKind::Kinematic => {
                RigidBodyBuilder::kinematic_velocity_based().ccd_enabled(desc.ccd_enabled)
            }
        }
        .pose(to_rapier_pose(position, rotation))
        .linear_damping(linear_damping)
        .angular_damping(angular_damping);

        if desc.kind != BodyKind::Static {
            rb_builder = rb_builder
                .linvel(to_rapier_vec(linvel))
                .angvel(to_rapier_vec(angvel));
        }

        let is_top_level_capsule = matches!(desc.shape, ColliderShape::CapsuleY { .. });
        let shared_shape = build_shared_shape(&desc.shape);
        let mut col_builder = ColliderBuilder::new(shared_shape)
            .friction(friction)
            .restitution(restitution)
            .collision_groups(to_rapier_groups(desc.collision_group))
            .sensor(desc.is_sensor);

        if is_top_level_capsule {
            col_builder = col_builder.active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS);
        }
        if desc.is_sensor {
            col_builder = col_builder.active_collision_types(
                ActiveCollisionTypes::default()
                    | ActiveCollisionTypes::KINEMATIC_FIXED
                    | ActiveCollisionTypes::KINEMATIC_KINEMATIC,
            );
        }

        if desc.kind == BodyKind::Dynamic {
            let mass = sanitize_positive(desc.mass, 1.0);
            col_builder = col_builder.mass(mass);
        } else if desc.mass.is_finite() && desc.mass > 0.0 {
            col_builder = col_builder.mass(desc.mass);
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

    /// Removes the rigid body identified by `id` along with its collider, any attached
    /// joints, and any stale sensor overlap records.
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

        for (index, jslot) in self.joint_slots.iter_mut().enumerate() {
            let attached = jslot
                .entry
                .as_ref()
                .is_some_and(|je| je.body_a == id || je.body_b == id);
            if attached {
                jslot.entry = None;
                jslot.generation = jslot.generation.wrapping_add(1);
                self.free_joint_slots.push(index as u32);
                self.live_joints = self.live_joints.saturating_sub(1);
            }
        }
        self.active_sensor_pairs
            .retain(|&(sensor, other)| sensor != id && other != id);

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

    /// Changes the simulation [`BodyKind`] of `id` (for example switching a kinematic
    /// ragdoll bone to [`BodyKind::Dynamic`]), recomputing mass properties and waking it.
    pub fn set_body_kind(&mut self, id: BodyId, kind: BodyKind) -> bool {
        let Some((body, collider)) = self.resolve_entry(id) else {
            return false;
        };
        let rb_type = match kind {
            BodyKind::Dynamic => RigidBodyType::Dynamic,
            BodyKind::Static => RigidBodyType::Fixed,
            BodyKind::Kinematic => RigidBodyType::KinematicVelocityBased,
        };
        let Some(rb) = self.world.bodies.get_mut(body) else {
            return false;
        };
        rb.set_body_type(rb_type, true);
        if kind == BodyKind::Dynamic {
            rb.recompute_mass_properties_from_colliders(&self.world.colliders);
            self.world.wake_up(body, true);
        } else if kind == BodyKind::Kinematic {
            self.world.wake_up(body, true);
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

    /// Applies an instantaneous impulse (`N·s`) at `point` (world space), inducing both linear and angular velocity.
    pub fn apply_impulse_at_point(&mut self, id: BodyId, impulse: Vec3, point: Vec3) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        let Some(rb) = self.world.bodies.get_mut(handle) else {
            return false;
        };
        rb.apply_impulse_at_point(
            to_rapier_vec(sanitize_vec3(impulse)),
            to_rapier_vec(sanitize_vec3(point)),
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

    /// Applies a continuous force (`N`) at the center of mass of `id` for the next step.
    pub fn apply_force(&mut self, id: BodyId, force: Vec3) -> bool {
        self.add_force(id, force)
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

    /// Applies a continuous force (`N`) at world-space `point` on `id` for the next step.
    pub fn apply_force_at_point(&mut self, id: BodyId, force: Vec3, point: Vec3) -> bool {
        self.add_force_at_point(id, force, point)
    }

    /// Applies a continuous torque (`N·m`) to `id` for the next step.
    pub fn apply_torque(&mut self, id: BodyId, torque: Vec3) -> bool {
        let Some(handle) = self.resolve_body(id) else {
            return false;
        };
        let Some(rb) = self.world.bodies.get_mut(handle) else {
            return false;
        };
        rb.add_torque(to_rapier_vec(sanitize_vec3(torque)), true);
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

    /// Connects `body_a` and `body_b` with a constraint described by `kind`, returning its
    /// opaque generational `JointId`, or `None` if either body is invalid or `body_a == body_b`.
    pub fn add_joint(
        &mut self,
        body_a: BodyId,
        body_b: BodyId,
        kind: JointKind,
    ) -> Option<JointId> {
        if body_a == body_b {
            return None;
        }
        let handle_a = self.resolve_body(body_a)?;
        let handle_b = self.resolve_body(body_b)?;
        let (joint, motor_axis) = build_generic_joint(kind);
        let handle = self.world.insert_impulse_joint(handle_a, handle_b, joint);

        let entry = JointEntry {
            handle,
            body_a,
            body_b,
            motor_axis,
        };
        let id = if let Some(index) = self.free_joint_slots.pop() {
            let slot = &mut self.joint_slots[index as usize];
            slot.entry = Some(entry);
            JointId {
                index,
                generation: slot.generation,
            }
        } else {
            let index = self.joint_slots.len() as u32;
            self.joint_slots.push(JointSlot {
                generation: 0,
                entry: Some(entry),
            });
            JointId {
                index,
                generation: 0,
            }
        };

        self.live_joints += 1;
        Some(id)
    }

    /// Removes the joint constraint identified by `id`.
    ///
    /// Returns `true` if a live joint was removed, or `false` if `id` was invalid or stale.
    pub fn remove_joint(&mut self, id: JointId) -> bool {
        let Some(slot) = self.joint_slots.get_mut(id.index as usize) else {
            return false;
        };
        if slot.generation != id.generation {
            return false;
        }
        let Some(entry) = slot.entry.take() else {
            return false;
        };

        slot.generation = slot.generation.wrapping_add(1);
        self.free_joint_slots.push(id.index);
        self.live_joints = self.live_joints.saturating_sub(1);
        self.world.remove_impulse_joint(entry.handle);
        true
    }

    /// Updates the motor parameters of a motorized joint (`Revolute` or `Prismatic`).
    ///
    /// Returns `false` if `id` is invalid, stale, or does not support a single-axis motor.
    pub fn set_joint_motor(&mut self, id: JointId, motor: JointMotor) -> bool {
        let Some((handle, body_a, body_b, motor_axis)) = self.resolve_joint(id) else {
            return false;
        };
        let Some(axis) = motor_axis else {
            return false;
        };
        let (target_pos, target_vel, stiffness, damping, max_force) = sanitize_motor(motor);
        let Some(joint) = self.world.impulse_joints.get_mut(handle, true) else {
            return false;
        };
        joint
            .data
            .set_motor(axis, target_pos, target_vel, stiffness, damping);
        joint.data.set_motor_max_force(axis, max_force);
        if let Some(ha) = self.resolve_body(body_a) {
            self.world.wake_up(ha, true);
        }
        if let Some(hb) = self.resolve_body(body_b) {
            self.world.wake_up(hb, true);
        }
        true
    }

    /// Advances the Rapier simulation by a single step of `dt` seconds and refreshes
    /// [`Self::contact_events`] and [`Self::trigger_events`].
    ///
    /// Non-finite or non-positive `dt` values are ignored.
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.contact_events.clear();
        self.trigger_events.clear();

        self.world.integration_parameters.dt = dt;
        self.world.step_with_events(&CapsuleContactHooks, &());

        self.collect_contact_events();
        self.collect_trigger_events();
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

    /// Casts a filtered ray from `origin` along `direction` up to `max_distance`.
    ///
    /// Ignores all sensor colliders, filters candidate colliders against `filter_mask`
    /// using their collision layer memberships, and optionally skips `exclude`.
    pub fn raycast_filtered(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
        filter_mask: u32,
        exclude: Option<BodyId>,
    ) -> Option<RayHit> {
        if !origin.is_finite()
            || !direction.is_finite()
            || !max_distance.is_finite()
            || max_distance <= 0.0
            || filter_mask == 0
        {
            return None;
        }
        let dir_len = direction.length();
        if dir_len <= 1e-8 {
            return None;
        }
        let dir = direction / dir_len;
        let ray = Ray::new(to_rapier_vec(origin), to_rapier_vec(dir));
        let predicate = |_, co: &rapier3d::prelude::Collider| {
            (co.collision_groups().memberships.bits() & filter_mask) != 0
        };
        let mut filter = QueryFilter::default()
            .exclude_sensors()
            .predicate(&predicate);
        if let Some(exclude_id) = exclude {
            if let Some(rb_handle) = self.resolve_body(exclude_id) {
                filter = filter.exclude_rigid_body(rb_handle);
            }
        }
        let (co_handle, hit) =
            self.world
                .cast_ray_and_get_normal(&ray, max_distance, true, filter)?;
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

    fn collect_contact_events(&mut self) {
        for pair in self.world.narrow_phase.contact_pairs() {
            if !pair.has_any_active_contact() {
                continue;
            }
            let id1 = self.collider_to_body.get(&pair.collider1).copied();
            let id2 = self.collider_to_body.get(&pair.collider2).copied();
            let (body_a, body_b, flip_normal) = match (id1, id2) {
                (Some(a), Some(b)) => (a, Some(b), false),
                (Some(a), None) => (a, None, false),
                (None, Some(b)) => (b, None, true),
                (None, None) => continue,
            };

            let (max_manifold_impulse, max_normal) = pair.max_impulse();
            let impulse = pair.total_impulse_magnitude().max(max_manifold_impulse);

            let (point, mut normal) = if let Some((manifold, contact)) = pair.find_deepest_contact()
            {
                let world_pt = self
                    .world
                    .colliders
                    .get(pair.collider1)
                    .map(|co1| {
                        let world_pos1 = match manifold.subshape_pos1() {
                            Some(sub) => *co1.position() * *sub,
                            None => *co1.position(),
                        };
                        from_rapier_vec(world_pos1 * contact.local_p1)
                    })
                    .unwrap_or(Vec3::ZERO);
                let n = if max_normal.length_squared() > 1e-8 {
                    from_rapier_vec(max_normal).normalize_or_zero()
                } else {
                    from_rapier_vec(manifold.data.normal).normalize_or_zero()
                };
                (world_pt, n)
            } else {
                let fallback_pt = self
                    .world
                    .colliders
                    .get(pair.collider1)
                    .or_else(|| self.world.colliders.get(pair.collider2))
                    .map(|co| from_rapier_vec(co.translation()))
                    .unwrap_or(Vec3::ZERO);
                let n = from_rapier_vec(max_normal).normalize_or_zero();
                (fallback_pt, n)
            };

            if flip_normal {
                normal = -normal;
            }

            self.contact_events.push(ContactEvent {
                body_a,
                body_b,
                point,
                normal,
                impulse: if impulse.is_finite() {
                    impulse.max(0.0)
                } else {
                    0.0
                },
            });
        }
    }

    fn collect_trigger_events(&mut self) {
        let mut current_pairs = HashSet::new();
        for (c1, c2, intersecting) in self.world.narrow_phase.intersection_pairs() {
            if !intersecting {
                continue;
            }
            let (Some(&id1), Some(&id2)) = (
                self.collider_to_body.get(&c1),
                self.collider_to_body.get(&c2),
            ) else {
                continue;
            };
            let s1 = self.world.colliders.get(c1).is_some_and(|c| c.is_sensor());
            let s2 = self.world.colliders.get(c2).is_some_and(|c| c.is_sensor());
            if s1 {
                current_pairs.insert((id1, id2));
            }
            if s2 {
                current_pairs.insert((id2, id1));
            }
        }

        for &(sensor, other) in &current_pairs {
            if !self.active_sensor_pairs.contains(&(sensor, other)) {
                self.trigger_events.push(TriggerEvent {
                    sensor,
                    other,
                    entered: true,
                });
            }
        }
        for &(sensor, other) in &self.active_sensor_pairs {
            if !current_pairs.contains(&(sensor, other)) {
                self.trigger_events.push(TriggerEvent {
                    sensor,
                    other,
                    entered: false,
                });
            }
        }
        self.trigger_events.sort_by_key(|ev| {
            (
                ev.sensor.index,
                ev.sensor.generation,
                ev.other.index,
                ev.other.generation,
                !ev.entered,
            )
        });
        self.active_sensor_pairs = current_pairs;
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

    fn resolve_joint(
        &self,
        id: JointId,
    ) -> Option<(ImpulseJointHandle, BodyId, BodyId, Option<JointAxis>)> {
        let slot = self.joint_slots.get(id.index as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.entry
            .as_ref()
            .map(|entry| (entry.handle, entry.body_a, entry.body_b, entry.motor_axis))
    }

    fn wake_touching_bodies(&mut self, collider: ColliderHandle) {
        let handles: Vec<RigidBodyHandle> = self
            .world
            .narrow_phase
            .contact_pairs_with(collider)
            .filter_map(|pair| {
                let other = if pair.collider1 == collider {
                    pair.collider2
                } else {
                    pair.collider1
                };
                self.world.colliders.get(other).and_then(|co| co.parent())
            })
            .collect();
        for body in handles {
            self.world.wake_up(body, true);
        }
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

fn static_world_groups() -> InteractionGroups {
    to_rapier_groups(CollisionGroup::new(CollisionGroup::LAYER_STATIC, u32::MAX))
}

#[inline]
fn to_rapier_groups(group: CollisionGroup) -> InteractionGroups {
    InteractionGroups::new(
        Group::from_bits_retain(group.memberships),
        Group::from_bits_retain(group.filters),
        InteractionTestMode::And,
    )
}

fn build_terrain_collider_builder(
    vertices: Vec<Vec3>,
    indices: Vec<[u32; 3]>,
) -> Option<ColliderBuilder> {
    if vertices.len() < 3 || indices.is_empty() {
        return None;
    }
    let vert_count = vertices.len() as u32;
    let valid_indices: Vec<[u32; 3]> = indices
        .into_iter()
        .filter(|&[a, b, c]| {
            a < vert_count && b < vert_count && c < vert_count && a != b && b != c && a != c
        })
        .collect();
    if valid_indices.is_empty() {
        return None;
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
    let builder = ColliderBuilder::trimesh(rapier_verts, valid_indices).ok()?;
    Some(
        builder
            .friction(TERRAIN_FRICTION)
            .restitution(DEFAULT_RESTITUTION)
            .collision_groups(static_world_groups()),
    )
}

fn build_shared_shape(shape: &ColliderShape) -> SharedShape {
    match shape {
        ColliderShape::Box { half_extents } => {
            let h = sanitize_vec3(*half_extents)
                .abs()
                .max(Vec3::splat(MIN_EXTENT));
            SharedShape::cuboid(h.x, h.y, h.z)
        }
        ColliderShape::Sphere { radius } => {
            let r = sanitize_positive(*radius, DEFAULT_SHAPE_EXTENT).max(MIN_EXTENT);
            SharedShape::ball(r)
        }
        ColliderShape::CapsuleY {
            half_height,
            radius,
        } => {
            let hh = sanitize_non_neg(*half_height, DEFAULT_HALF_HEIGHT);
            let r = sanitize_positive(*radius, DEFAULT_CAPSULE_EXTENT).max(MIN_EXTENT);
            SharedShape::capsule_y(hh, r)
        }
        ColliderShape::Cylinder {
            half_height,
            radius,
        } => {
            let hh = sanitize_positive(*half_height, DEFAULT_HALF_HEIGHT).max(MIN_EXTENT);
            let r = sanitize_positive(*radius, DEFAULT_SHAPE_EXTENT).max(MIN_EXTENT);
            SharedShape::cylinder(hh, r)
        }
        ColliderShape::Cone {
            half_height,
            radius,
        } => {
            let hh = sanitize_positive(*half_height, DEFAULT_HALF_HEIGHT).max(MIN_EXTENT);
            let r = sanitize_positive(*radius, DEFAULT_SHAPE_EXTENT).max(MIN_EXTENT);
            SharedShape::cone(hh, r)
        }
        ColliderShape::ConvexHull { points } => {
            let rapier_pts: Vec<Vector> = points
                .iter()
                .copied()
                .filter(|p| p.is_finite())
                .map(to_rapier_vec)
                .collect();
            if rapier_pts.len() >= 4 {
                if let Some(hull) = SharedShape::convex_hull(&rapier_pts) {
                    return hull;
                }
            }
            bounding_box_fallback(points)
        }
        ColliderShape::TriMesh { vertices, indices } => {
            let vert_count = vertices.len() as u32;
            let valid_indices: Vec<[u32; 3]> = indices
                .iter()
                .copied()
                .filter(|&[a, b, c]| {
                    a < vert_count && b < vert_count && c < vert_count && a != b && b != c && a != c
                })
                .collect();
            if vertices.len() >= 3 && !valid_indices.is_empty() {
                let rapier_verts: Vec<Vector> = vertices
                    .iter()
                    .copied()
                    .map(|v| {
                        if v.is_finite() {
                            to_rapier_vec(v)
                        } else {
                            Vector::ZERO
                        }
                    })
                    .collect();
                if let Ok(mesh) = SharedShape::trimesh(rapier_verts, valid_indices) {
                    return mesh;
                }
            }
            bounding_box_fallback(vertices)
        }
        ColliderShape::Compound { parts } => {
            if parts.is_empty() {
                return SharedShape::cuboid(MIN_EXTENT, MIN_EXTENT, MIN_EXTENT);
            }
            let rapier_parts: Vec<(Pose, SharedShape)> = parts
                .iter()
                .map(|(offset, rot, child)| {
                    (
                        to_rapier_pose(sanitize_vec3(*offset), sanitize_quat(*rot)),
                        build_shared_shape(child),
                    )
                })
                .collect();
            SharedShape::compound(rapier_parts)
        }
    }
}

fn bounding_box_fallback(points: &[Vec3]) -> SharedShape {
    let mut mins = Vec3::splat(f32::INFINITY);
    let mut maxs = Vec3::splat(f32::NEG_INFINITY);
    let mut count = 0usize;
    for &p in points {
        if p.is_finite() {
            mins = mins.min(p);
            maxs = maxs.max(p);
            count += 1;
        }
    }
    if count == 0 {
        return SharedShape::cuboid(MIN_EXTENT, MIN_EXTENT, MIN_EXTENT);
    }
    let center = (mins + maxs) * 0.5;
    let half = ((maxs - mins) * 0.5).max(Vec3::splat(MIN_EXTENT));
    let cuboid = SharedShape::cuboid(half.x, half.y, half.z);
    if center.length_squared() > 1e-8 {
        SharedShape::compound(vec![(
            Pose::from_parts(to_rapier_vec(center), Rotation::IDENTITY),
            cuboid,
        )])
    } else {
        cuboid
    }
}

fn build_generic_joint(kind: JointKind) -> (GenericJoint, Option<JointAxis>) {
    let (mut generic, motor_axis): (GenericJoint, Option<JointAxis>) = match kind {
        JointKind::Fixed {
            anchor_a,
            frame_a,
            anchor_b,
            frame_b,
        } => {
            let joint = FixedJointBuilder::new()
                .local_frame1(to_rapier_pose(
                    sanitize_vec3(anchor_a),
                    sanitize_quat(frame_a),
                ))
                .local_frame2(to_rapier_pose(
                    sanitize_vec3(anchor_b),
                    sanitize_quat(frame_b),
                ))
                .build();
            (joint.into(), None)
        }
        JointKind::Revolute {
            anchor_a,
            anchor_b,
            axis,
            limits,
            motor,
        } => {
            let mut builder = RevoluteJointBuilder::new(to_rapier_vec(sanitize_axis(axis)))
                .local_anchor1(to_rapier_vec(sanitize_vec3(anchor_a)))
                .local_anchor2(to_rapier_vec(sanitize_vec3(anchor_b)));
            if let Some(lim) = limits.and_then(sanitize_limits) {
                builder = builder.limits(lim);
            }
            if let Some(m) = motor {
                let (pos, vel, stiffness, damping, max_force) = sanitize_motor(m);
                builder = builder
                    .motor(pos, vel, stiffness, damping)
                    .motor_max_force(max_force);
            }
            (builder.build().into(), Some(JointAxis::AngX))
        }
        JointKind::Spherical {
            anchor_a,
            anchor_b,
            swing_limit,
        } => {
            let mut builder = SphericalJointBuilder::new()
                .local_anchor1(to_rapier_vec(sanitize_vec3(anchor_a)))
                .local_anchor2(to_rapier_vec(sanitize_vec3(anchor_b)));
            if let Some(limit) = swing_limit {
                if limit.is_finite() {
                    let clamped = limit.abs().min(std::f32::consts::PI);
                    builder = builder
                        .limits(JointAxis::AngX, [-clamped, clamped])
                        .limits(JointAxis::AngY, [-clamped, clamped])
                        .limits(JointAxis::AngZ, [-clamped, clamped]);
                }
            }
            (builder.build().into(), None)
        }
        JointKind::Prismatic {
            anchor_a,
            anchor_b,
            axis,
            limits,
            motor,
        } => {
            let mut builder = PrismaticJointBuilder::new(to_rapier_vec(sanitize_axis(axis)))
                .local_anchor1(to_rapier_vec(sanitize_vec3(anchor_a)))
                .local_anchor2(to_rapier_vec(sanitize_vec3(anchor_b)));
            if let Some(lim) = limits.and_then(sanitize_limits) {
                builder = builder.limits(lim);
            }
            if let Some(m) = motor {
                let (pos, vel, stiffness, damping, max_force) = sanitize_motor(m);
                builder = builder
                    .set_motor(pos, vel, stiffness, damping)
                    .motor_max_force(max_force);
            }
            (builder.build().into(), Some(JointAxis::LinX))
        }
        JointKind::Spring {
            anchor_a,
            anchor_b,
            rest_length,
            stiffness,
            damping,
        } => {
            let joint = SpringJointBuilder::new(
                sanitize_non_neg(rest_length, 0.0),
                sanitize_non_neg(stiffness, 0.0),
                sanitize_non_neg(damping, 0.0),
            )
            .local_anchor1(to_rapier_vec(sanitize_vec3(anchor_a)))
            .local_anchor2(to_rapier_vec(sanitize_vec3(anchor_b)))
            .build();
            return (joint.into(), None);
        }
    };
    // Rigid constraint joints (hinges, ball sockets, sliders, welds) disable contacts between
    // their directly coupled bodies so overlapping pivot geometry never fights motors or limits.
    generic.set_contacts_enabled(false);
    (generic, motor_axis)
}

#[inline]
fn sanitize_axis(axis: Vec3) -> Vec3 {
    if axis.is_finite() && axis.length_squared() > 1e-8 {
        axis.normalize()
    } else {
        Vec3::Y
    }
}

#[inline]
fn sanitize_limits(limits: [f32; 2]) -> Option<[f32; 2]> {
    if !limits[0].is_finite() || !limits[1].is_finite() {
        return None;
    }
    if limits[0] <= limits[1] {
        Some(limits)
    } else {
        Some([limits[1], limits[0]])
    }
}

#[inline]
fn sanitize_motor(motor: JointMotor) -> (f32, f32, f32, f32, f32) {
    let target_position = if motor.target_position.is_finite() {
        motor.target_position
    } else {
        0.0
    };
    let target_velocity = if motor.target_velocity.is_finite() {
        motor.target_velocity
    } else {
        0.0
    };
    let stiffness = sanitize_non_neg(motor.stiffness, 0.0);
    let damping = sanitize_non_neg(motor.damping, 0.0);
    let max_force = sanitize_non_neg(motor.max_force, f32::MAX);
    (
        target_position,
        target_velocity,
        stiffness,
        damping,
        max_force,
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_quad_mesh(
        center_x: f32,
        center_z: f32,
        half_size: f32,
        y: f32,
    ) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let verts = vec![
            Vec3::new(center_x - half_size, y, center_z - half_size),
            Vec3::new(center_x + half_size, y, center_z - half_size),
            Vec3::new(center_x + half_size, y, center_z + half_size),
            Vec3::new(center_x - half_size, y, center_z + half_size),
        ];
        let indices = vec![[0, 2, 1], [0, 3, 2]];
        (verts, indices)
    }

    #[test]
    fn rich_collider_shapes_collide_and_settle() {
        let mut engine = PhysicsEngine::new();
        engine.set_floor_y(None);

        // Static trimesh platform at y = 0.
        let (verts, indices) = flat_quad_mesh(0.0, 0.0, 20.0, 0.0);
        let platform = engine.add_body(BodyDesc::static_trimesh(Vec3::ZERO, verts, indices));

        let cylinder = engine.add_body(BodyDesc::dynamic_cylinder(
            Vec3::new(-6.0, 2.0, 0.0),
            0.5,
            0.4,
            1.0,
        ));
        let cone = engine.add_body(BodyDesc::dynamic_cone(
            Vec3::new(-3.0, 2.0, 0.0),
            0.5,
            0.4,
            1.0,
        ));
        // Octahedral convex hull with half-height 0.5.
        let hull_pts = vec![
            Vec3::new(0.0, 0.5, 0.0),
            Vec3::new(0.0, -0.5, 0.0),
            Vec3::new(0.5, 0.0, 0.0),
            Vec3::new(-0.5, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.5),
            Vec3::new(0.0, 0.0, -0.5),
        ];
        let hull = engine.add_body(BodyDesc::dynamic_convex_hull(
            Vec3::new(0.0, 2.0, 0.0),
            hull_pts,
            1.0,
        ));
        let compound = engine.add_body(BodyDesc::dynamic_compound(
            Vec3::new(3.0, 2.0, 0.0),
            vec![
                (
                    Vec3::new(-0.4, 0.0, 0.0),
                    Quat::IDENTITY,
                    ColliderShape::Box {
                        half_extents: Vec3::splat(0.3),
                    },
                ),
                (
                    Vec3::new(0.4, 0.0, 0.0),
                    Quat::IDENTITY,
                    ColliderShape::Sphere { radius: 0.3 },
                ),
            ],
            2.0,
        ));
        // Degenerate convex hull & trimesh fall back gracefully without panicking.
        let degenerate_hull = engine.add_body(BodyDesc::dynamic_convex_hull(
            Vec3::new(6.0, 2.0, 0.0),
            vec![Vec3::new(-0.2, -0.2, -0.2), Vec3::new(0.2, 0.2, 0.2)],
            1.0,
        ));
        let degenerate_mesh = engine.add_body(BodyDesc::static_trimesh(
            Vec3::new(10.0, 0.0, 0.0),
            vec![Vec3::ZERO],
            vec![],
        ));

        for _ in 0..120 {
            engine.step(1.0 / 60.0);
        }

        assert!(engine.body(platform).is_some());
        assert!(engine.body(degenerate_mesh).is_some());
        for (label, id, expected_min_y) in [
            ("cylinder", cylinder, 0.35),
            ("cone", cone, 0.2),
            ("hull", hull, 0.2),
            ("compound", compound, 0.2),
            ("degenerate_hull", degenerate_hull, 0.1),
        ] {
            let state = engine.body(id).expect("body must exist");
            assert!(
                state.position.y >= expected_min_y && state.position.y < 1.2,
                "{label} should settle on trimesh platform, got y={}",
                state.position.y
            );
        }
    }

    #[test]
    fn collision_group_layer_filtering() {
        let g_player = CollisionGroup::new(
            CollisionGroup::LAYER_PLAYER,
            CollisionGroup::LAYER_STATIC | CollisionGroup::LAYER_DYNAMIC,
        );
        let g_debris =
            CollisionGroup::new(CollisionGroup::LAYER_DEBRIS, CollisionGroup::LAYER_STATIC);
        let g_static = CollisionGroup::new(CollisionGroup::LAYER_STATIC, u32::MAX);
        assert!(g_player.matches(g_static));
        assert!(g_debris.matches(g_static));
        assert!(!g_player.matches(g_debris));
        assert_eq!(CollisionGroup::default(), CollisionGroup::ALL);

        // Two bodies on non-matching masks pass straight through each other.
        let mut engine = PhysicsEngine::new();
        engine.set_gravity(Vec3::ZERO);
        engine.set_floor_y(None);

        let a = engine.add_body(
            BodyDesc::dynamic_sphere(Vec3::new(-2.0, 1.0, 0.0), 0.5, 1.0)
                .with_linear_velocity(Vec3::new(6.0, 0.0, 0.0))
                .with_collision_group(CollisionGroup::new(
                    CollisionGroup::LAYER_PLAYER,
                    CollisionGroup::LAYER_STATIC,
                )),
        );
        let b = engine.add_body(
            BodyDesc::dynamic_sphere(Vec3::new(2.0, 1.0, 0.0), 0.5, 1.0)
                .with_linear_velocity(Vec3::new(-6.0, 0.0, 0.0))
                .with_collision_group(CollisionGroup::new(
                    CollisionGroup::LAYER_DEBRIS,
                    CollisionGroup::LAYER_STATIC,
                )),
        );

        for _ in 0..60 {
            engine.step(1.0 / 60.0);
        }
        assert!(
            engine.body(a).unwrap().position.x > 1.5,
            "non-matching body A should pass through B"
        );
        assert!(
            engine.body(b).unwrap().position.x < -1.5,
            "non-matching body B should pass through A"
        );

        // Two bodies on matching masks collide and reverse velocity.
        let c = engine.add_body(
            BodyDesc::dynamic_sphere(Vec3::new(-2.0, 5.0, 0.0), 0.5, 1.0)
                .with_linear_velocity(Vec3::new(6.0, 0.0, 0.0))
                .with_restitution(1.0)
                .with_collision_group(CollisionGroup::new(
                    CollisionGroup::LAYER_DYNAMIC,
                    CollisionGroup::LAYER_DYNAMIC,
                )),
        );
        let d = engine.add_body(
            BodyDesc::dynamic_sphere(Vec3::new(2.0, 5.0, 0.0), 0.5, 1.0)
                .with_linear_velocity(Vec3::new(-6.0, 0.0, 0.0))
                .with_restitution(1.0)
                .with_collision_group(CollisionGroup::new(
                    CollisionGroup::LAYER_DYNAMIC,
                    CollisionGroup::LAYER_DYNAMIC,
                )),
        );

        for _ in 0..60 {
            engine.step(1.0 / 60.0);
        }
        assert!(
            engine.body(c).unwrap().position.x < -0.2,
            "matching body C should bounce back left"
        );
        assert!(
            engine.body(d).unwrap().position.x > 0.2,
            "matching body D should bounce back right"
        );
    }

    #[test]
    fn sensor_trigger_enter_and_exit_events() {
        let mut engine = PhysicsEngine::new();
        engine.set_gravity(Vec3::ZERO);
        engine.set_floor_y(None);

        let sensor = engine.add_body(BodyDesc::sensor_box(Vec3::ZERO, Vec3::splat(1.0)));
        let mover = engine.add_body(
            BodyDesc::dynamic_sphere(Vec3::new(-3.0, 0.0, 0.0), 0.4, 1.0)
                .with_linear_velocity(Vec3::new(6.0, 0.0, 0.0)),
        );

        let mut entered_count = 0usize;
        let mut exited_count = 0usize;
        for _ in 0..90 {
            engine.step(1.0 / 60.0);
            for ev in engine.trigger_events() {
                if ev.sensor == sensor && ev.other == mover {
                    if ev.entered {
                        entered_count += 1;
                    } else {
                        exited_count += 1;
                    }
                }
            }
        }

        assert_eq!(entered_count, 1, "expected exactly one sensor enter event");
        assert_eq!(exited_count, 1, "expected exactly one sensor exit event");
        assert!(
            engine.body(mover).unwrap().position.x > 2.5,
            "sensor must not physically block moving body"
        );

        // Removing a body while overlapping a sensor must clean up stale sensor pairs.
        let sensor2 = engine.add_body(BodyDesc::sensor_sphere(Vec3::new(0.0, 5.0, 0.0), 1.0));
        let transient =
            engine.add_body(BodyDesc::dynamic_sphere(Vec3::new(0.0, 5.0, 0.0), 0.3, 1.0));
        engine.step(1.0 / 60.0);
        assert!(engine.trigger_events().contains(&TriggerEvent {
            sensor: sensor2,
            other: transient,
            entered: true,
        }));
        assert!(engine.remove_body(transient));
        engine.step(1.0 / 60.0);
        assert!(
            engine
                .trigger_events()
                .iter()
                .all(|ev| ev.other != transient),
            "removed body must not leave stale trigger pairs"
        );
    }

    #[test]
    fn kinematic_body_triggers_static_sensor() {
        let mut engine = PhysicsEngine::new();
        engine.set_gravity(Vec3::ZERO);
        engine.set_floor_y(None);

        let sensor = engine.add_body(BodyDesc::sensor_box(Vec3::ZERO, Vec3::splat(1.0)));
        let player = engine.add_body(
            BodyDesc::kinematic_capsule(Vec3::new(-3.0, 0.0, 0.0), 0.5, 0.3)
                .with_linear_velocity(Vec3::new(6.0, 0.0, 0.0)),
        );

        let mut entered = 0usize;
        let mut exited = 0usize;
        for _ in 0..90 {
            engine.step(1.0 / 60.0);
            for ev in engine.trigger_events() {
                if ev.sensor == sensor && ev.other == player {
                    if ev.entered {
                        entered += 1;
                    } else {
                        exited += 1;
                    }
                }
            }
        }
        assert_eq!(entered, 1);
        assert_eq!(exited, 1);
    }

    #[test]
    fn contact_event_reports_high_speed_impact_impulse() {
        let mut engine = PhysicsEngine::new();
        engine.set_gravity(Vec3::ZERO);
        engine.set_floor_y(None);

        let wall = engine.add_body(BodyDesc::static_box(
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.5, 2.0, 2.0),
        ));
        let projectile = engine.add_body(
            BodyDesc::dynamic_sphere(Vec3::new(-3.0, 1.0, 0.0), 0.4, 2.0)
                .with_linear_velocity(Vec3::new(25.0, 0.0, 0.0))
                .with_restitution(0.5)
                .with_ccd(true),
        );

        let mut peak_event: Option<ContactEvent> = None;
        for _ in 0..30 {
            engine.step(1.0 / 60.0);
            for &ev in engine.contact_events() {
                let involves_pair = (ev.body_a == projectile && ev.body_b == Some(wall))
                    || (ev.body_a == wall && ev.body_b == Some(projectile));
                if involves_pair
                    && peak_event
                        .map(|best| ev.impulse > best.impulse)
                        .unwrap_or(true)
                {
                    peak_event = Some(ev);
                }
            }
        }

        let impact = peak_event.expect("high-speed impact should generate a ContactEvent");
        assert!(
            impact.impulse > 10.0,
            "expected large impact impulse, got {}",
            impact.impulse
        );
        assert!(impact.point.is_finite());
        assert!(
            (impact.normal.length() - 1.0).abs() < 0.05,
            "contact normal should be unit length, got {:?}",
            impact.normal
        );
    }

    #[test]
    fn revolute_joint_motor_and_angular_limits() {
        let mut engine = PhysicsEngine::new();
        engine.set_gravity(Vec3::ZERO);
        engine.set_floor_y(None);

        // Motorized spinning rotor around Y.
        let hub = engine.add_body(BodyDesc::static_box(Vec3::ZERO, Vec3::splat(0.2)));
        let rotor = engine.add_body(BodyDesc::dynamic_box(
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.1, 0.2),
            1.0,
        ));
        let motor_joint = engine
            .add_joint(
                hub,
                rotor,
                JointKind::Revolute {
                    anchor_a: Vec3::ZERO,
                    anchor_b: Vec3::new(-1.0, 0.0, 0.0),
                    axis: Vec3::Y,
                    limits: None,
                    motor: Some(JointMotor {
                        target_position: 0.0,
                        target_velocity: 4.0,
                        stiffness: 0.0,
                        damping: 20.0,
                        max_force: 200.0,
                    }),
                },
            )
            .expect("revolute joint should attach");

        for _ in 0..30 {
            engine.step(1.0 / 60.0);
        }
        let vel_pos = engine.body(rotor).unwrap().angular_velocity.y;
        assert!(
            vel_pos > 1.5,
            "revolute motor should spin rotor positively around Y, got {vel_pos}"
        );

        // Reverse motor via set_joint_motor.
        assert!(engine.set_joint_motor(
            motor_joint,
            JointMotor {
                target_position: 0.0,
                target_velocity: -4.0,
                stiffness: 0.0,
                damping: 25.0,
                max_force: 250.0,
            },
        ));
        for _ in 0..75 {
            engine.step(1.0 / 60.0);
        }
        let vel_neg = engine.body(rotor).unwrap().angular_velocity.y;
        assert!(
            vel_neg < -1.5,
            "updated motor should reverse rotor spin, got {vel_neg}"
        );

        // Limited revolute hinge respects [-0.5, 0.5] rad bounds even under torque.
        let post = engine.add_body(BodyDesc::static_box(
            Vec3::new(5.0, 0.0, 0.0),
            Vec3::splat(0.2),
        ));
        let door = engine.add_body(BodyDesc::dynamic_box(
            Vec3::new(6.0, 0.0, 0.0),
            Vec3::new(1.0, 0.5, 0.1),
            1.0,
        ));
        engine
            .add_joint(
                post,
                door,
                JointKind::Revolute {
                    anchor_a: Vec3::ZERO,
                    anchor_b: Vec3::new(-1.0, 0.0, 0.0),
                    axis: Vec3::Y,
                    limits: Some([-0.5, 0.5]),
                    motor: None,
                },
            )
            .expect("limited revolute joint should attach");
        for _ in 0..60 {
            engine.apply_torque(door, Vec3::new(0.0, 15.0, 0.0));
            engine.step(1.0 / 60.0);
        }
        let (_, angle) = engine.body(door).unwrap().rotation.to_axis_angle();
        assert!(
            angle <= 0.65,
            "revolute limit should constrain door rotation near 0.5 rad, got {angle}"
        );
    }

    #[test]
    fn spherical_fixed_prismatic_spring_joints_and_body_removal_cleanup() {
        let mut engine = PhysicsEngine::new();
        engine.set_floor_y(None);

        // Fixed joint holds dynamic child rigidly to static anchor under gravity.
        let anchor_fixed = engine.add_body(BodyDesc::static_box(
            Vec3::new(-6.0, 5.0, 0.0),
            Vec3::splat(0.2),
        ));
        let fixed_child = engine.add_body(BodyDesc::dynamic_box(
            Vec3::new(-6.0, 4.0, 0.0),
            Vec3::splat(0.3),
            1.0,
        ));
        let j_fixed = engine
            .add_joint(
                anchor_fixed,
                fixed_child,
                JointKind::Fixed {
                    anchor_a: Vec3::new(0.0, -1.0, 0.0),
                    frame_a: Quat::IDENTITY,
                    anchor_b: Vec3::ZERO,
                    frame_b: Quat::IDENTITY,
                },
            )
            .unwrap();

        // Spherical joint hangs a pendulum bob at fixed radius.
        let pivot = engine.add_body(BodyDesc::static_box(
            Vec3::new(-2.0, 5.0, 0.0),
            Vec3::splat(0.2),
        ));
        let bob = engine.add_body(BodyDesc::dynamic_sphere(
            Vec3::new(-1.0, 5.0, 0.0),
            0.25,
            1.0,
        ));
        let j_spherical = engine
            .add_joint(
                pivot,
                bob,
                JointKind::Spherical {
                    anchor_a: Vec3::ZERO,
                    anchor_b: Vec3::new(-1.0, 0.0, 0.0),
                    swing_limit: Some(1.0),
                },
            )
            .unwrap();

        // Prismatic joint slides vertically within [-1.0, 1.0].
        let rail = engine.add_body(BodyDesc::static_box(
            Vec3::new(2.0, 5.0, 0.0),
            Vec3::splat(0.2),
        ));
        let slider = engine.add_body(BodyDesc::dynamic_box(
            Vec3::new(2.0, 5.0, 0.0),
            Vec3::splat(0.3),
            1.0,
        ));
        let j_prismatic = engine
            .add_joint(
                rail,
                slider,
                JointKind::Prismatic {
                    anchor_a: Vec3::ZERO,
                    anchor_b: Vec3::ZERO,
                    axis: Vec3::Y,
                    limits: Some([-1.0, 1.0]),
                    motor: None,
                },
            )
            .unwrap();

        // Spring joint suspends a weight under gravity.
        let ceiling = engine.add_body(BodyDesc::static_box(
            Vec3::new(6.0, 5.0, 0.0),
            Vec3::splat(0.2),
        ));
        let weight = engine.add_body(BodyDesc::dynamic_sphere(Vec3::new(6.0, 3.0, 0.0), 0.3, 1.0));
        let j_spring = engine
            .add_joint(
                ceiling,
                weight,
                JointKind::Spring {
                    anchor_a: Vec3::ZERO,
                    anchor_b: Vec3::ZERO,
                    rest_length: 1.5,
                    stiffness: 80.0,
                    damping: 8.0,
                },
            )
            .unwrap();

        assert_eq!(engine.joint_count(), 4);
        // Self-joint is rejected.
        assert!(engine
            .add_joint(
                ceiling,
                ceiling,
                JointKind::Spring {
                    anchor_a: Vec3::ZERO,
                    anchor_b: Vec3::ZERO,
                    rest_length: 1.0,
                    stiffness: 10.0,
                    damping: 1.0,
                },
            )
            .is_none());

        for _ in 0..90 {
            engine.step(1.0 / 60.0);
        }

        // Fixed body stayed pinned near (-6, 4, 0).
        assert!(
            (engine.body(fixed_child).unwrap().position - Vec3::new(-6.0, 4.0, 0.0)).length() < 0.1
        );
        // Spherical bob stayed ~1m from pivot.
        let bob_dist = (engine.body(bob).unwrap().position - Vec3::new(-2.0, 5.0, 0.0)).length();
        assert!(
            (bob_dist - 1.0).abs() < 0.15,
            "spherical bob should maintain ~1m tether, got {bob_dist}"
        );
        // Prismatic slider stopped at lower limit y = 4.0 without drifting off X/Z.
        let slider_pos = engine.body(slider).unwrap().position;
        assert!(
            (slider_pos.x - 2.0).abs() < 0.05 && slider_pos.y >= 3.9,
            "prismatic slider should remain on rail within limits, got {slider_pos:?}"
        );
        // Spring weight is held up by spring instead of free-falling far below.
        let weight_y = engine.body(weight).unwrap().position.y;
        assert!(
            weight_y > 2.5 && weight_y < 4.5,
            "spring should suspend weight, got y={weight_y}"
        );

        // Removing a single joint decrements count and invalidates handle.
        assert!(engine.remove_joint(j_fixed));
        assert!(!engine.remove_joint(j_fixed));
        assert_eq!(engine.joint_count(), 3);

        // Removing bodies automatically cleans up attached joints.
        assert!(engine.remove_body(bob));
        assert_eq!(engine.joint_count(), 2);
        assert!(!engine.remove_joint(j_spherical));

        assert!(engine.remove_body(slider));
        assert!(engine.remove_body(weight));
        assert_eq!(engine.joint_count(), 0);
        assert!(!engine.remove_joint(j_prismatic));
        assert!(!engine.remove_joint(j_spring));
    }

    #[test]
    fn raycast_filtered_excludes_body_sensors_and_non_matching_layers() {
        let mut engine = PhysicsEngine::new();
        engine.set_floor_y(Some(0.0));

        // Stack along -Y from y=10:
        // y=8: chassis (LAYER_VEHICLE) - excluded
        // y=6: sensor (LAYER_SENSOR) - ignored because sensor
        // y=4: debris (LAYER_DEBRIS) - ignored when filter_mask = LAYER_STATIC | LAYER_VEHICLE
        // y=2: platform (LAYER_STATIC) - should be hit!
        let chassis = engine.add_body(
            BodyDesc::dynamic_box(Vec3::new(0.0, 8.0, 0.0), Vec3::splat(0.5), 10.0)
                .with_collision_group(CollisionGroup::new(CollisionGroup::LAYER_VEHICLE, u32::MAX)),
        );
        let _sensor = engine.add_body(BodyDesc::sensor_box(
            Vec3::new(0.0, 6.0, 0.0),
            Vec3::splat(0.5),
        ));
        let debris = engine.add_body(
            BodyDesc::static_box(Vec3::new(0.0, 4.0, 0.0), Vec3::splat(0.5)).with_collision_group(
                CollisionGroup::new(CollisionGroup::LAYER_DEBRIS, CollisionGroup::LAYER_STATIC),
            ),
        );
        let platform = engine.add_body(
            BodyDesc::static_box(Vec3::new(0.0, 2.0, 0.0), Vec3::splat(0.5))
                .with_collision_group(CollisionGroup::new(CollisionGroup::LAYER_STATIC, u32::MAX)),
        );

        let hit = engine
            .raycast_filtered(
                Vec3::new(0.0, 10.0, 0.0),
                Vec3::NEG_Y,
                15.0,
                CollisionGroup::LAYER_STATIC | CollisionGroup::LAYER_VEHICLE,
                Some(chassis),
            )
            .expect("filtered ray should skip chassis, sensor, and debris and hit platform");
        assert_eq!(hit.body, Some(platform));
        assert!((hit.point.y - 2.5).abs() < 0.05);

        // If we filter only LAYER_DEBRIS, it hits debris.
        let debris_hit = engine
            .raycast_filtered(
                Vec3::new(0.0, 10.0, 0.0),
                Vec3::NEG_Y,
                15.0,
                CollisionGroup::LAYER_DEBRIS,
                None,
            )
            .expect("debris-only ray should hit debris");
        assert_eq!(debris_hit.body, Some(debris));

        // Removing platform lets LAYER_STATIC ray hit the default floor at y = 0.
        assert!(engine.remove_body(platform));
        let floor_hit = engine
            .raycast_filtered(
                Vec3::new(0.0, 10.0, 0.0),
                Vec3::NEG_Y,
                15.0,
                CollisionGroup::LAYER_STATIC,
                Some(chassis),
            )
            .expect("ray should hit static floor at y = 0");
        assert_eq!(floor_hit.body, None);
        assert!(floor_hit.point.y.abs() < 0.05);
    }

    #[test]
    fn streamed_terrain_chunks_support_and_release_dynamic_bodies() {
        let mut engine = PhysicsEngine::new();
        engine.set_floor_y(None);

        let (v0, i0) = flat_quad_mesh(0.0, 0.0, 5.0, 0.0);
        let (v1, i1) = flat_quad_mesh(10.0, 0.0, 5.0, 0.0);
        assert!(engine.add_terrain_chunk((0, 0), v0, i0));
        assert!(engine.add_terrain_chunk((1, 0), v1, i1));
        assert!(engine.has_terrain_chunk((0, 0)));
        assert!(engine.has_terrain_chunk((1, 0)));
        assert_eq!(engine.terrain_chunk_count(), 2);

        let crate_a = engine.add_body(BodyDesc::dynamic_box(
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::splat(0.5),
            1.0,
        ));
        let crate_b = engine.add_body(BodyDesc::dynamic_box(
            Vec3::new(10.0, 2.0, 0.0),
            Vec3::splat(0.5),
            1.0,
        ));

        for _ in 0..90 {
            engine.step(1.0 / 60.0);
        }
        assert!(
            (engine.body(crate_a).unwrap().position.y - 0.5).abs() < 0.08,
            "crate A should rest on tile (0, 0)"
        );
        assert!(
            (engine.body(crate_b).unwrap().position.y - 0.5).abs() < 0.08,
            "crate B should rest on tile (1, 0)"
        );

        // Filtered static raycast hits the streamed terrain chunk (body == None).
        let tile_hit = engine
            .raycast_filtered(
                Vec3::new(0.0, 3.0, 2.0),
                Vec3::NEG_Y,
                10.0,
                CollisionGroup::LAYER_STATIC,
                None,
            )
            .expect("static ray should hit streamed terrain chunk");
        assert_eq!(tile_hit.body, None);
        assert!(tile_hit.point.y.abs() < 0.05);

        // Put crate_a to sleep then unmount tile (0, 0) — crate_a must wake and fall while crate_b stays supported.
        engine.sleep_body(crate_a);
        engine.step(1.0 / 60.0);
        assert!(engine.remove_terrain_chunk((0, 0)));
        assert!(!engine.has_terrain_chunk((0, 0)));
        assert_eq!(engine.terrain_chunk_count(), 1);

        for _ in 0..60 {
            engine.step(1.0 / 60.0);
        }
        assert!(
            engine.body(crate_a).unwrap().position.y < -2.0,
            "crate A should fall once tile (0, 0) is removed"
        );
        assert!(
            (engine.body(crate_b).unwrap().position.y - 0.5).abs() < 0.08,
            "crate B should remain supported by tile (1, 0)"
        );

        // Clear remaining chunks.
        engine.clear_terrain_chunks();
        assert_eq!(engine.terrain_chunk_count(), 0);
        assert!(!engine.has_terrain_chunk((1, 0)));
    }

    #[test]
    fn set_body_kind_damping_and_force_torque_controls() {
        let mut engine = PhysicsEngine::new();
        engine.set_floor_y(Some(0.0));

        // Kinematic body stays hovering until switched to Dynamic (ragdoll collapse pattern).
        let limb = engine.add_body(BodyDesc::kinematic_box(
            Vec3::new(0.0, 4.0, 0.0),
            Vec3::new(0.15, 0.4, 0.15),
        ));
        for _ in 0..30 {
            engine.step(1.0 / 60.0);
        }
        assert!(
            (engine.body(limb).unwrap().position.y - 4.0).abs() < 0.01,
            "kinematic body should ignore gravity"
        );

        assert!(engine.set_body_kind(limb, BodyKind::Dynamic));
        for _ in 0..90 {
            engine.step(1.0 / 60.0);
        }
        assert!(
            engine.body(limb).unwrap().position.y < 1.0,
            "body switched from Kinematic to Dynamic should fall under gravity"
        );

        // Damping slows linear and angular velocity compared to undamped body.
        engine.set_gravity(Vec3::ZERO);
        let damped = engine.add_body(
            BodyDesc::dynamic_box(Vec3::new(-3.0, 3.0, 0.0), Vec3::splat(0.4), 1.0)
                .with_linear_velocity(Vec3::new(5.0, 0.0, 0.0))
                .with_angular_velocity(Vec3::new(0.0, 5.0, 0.0))
                .with_damping(4.0, 4.0),
        );
        let undamped = engine.add_body(
            BodyDesc::dynamic_box(Vec3::new(3.0, 3.0, 0.0), Vec3::splat(0.4), 1.0)
                .with_linear_velocity(Vec3::new(5.0, 0.0, 0.0))
                .with_angular_velocity(Vec3::new(0.0, 5.0, 0.0))
                .with_damping(0.0, 0.0),
        );
        for _ in 0..30 {
            engine.step(1.0 / 60.0);
        }
        assert!(
            engine.body(damped).unwrap().linear_velocity.length()
                < engine.body(undamped).unwrap().linear_velocity.length() * 0.5
        );
        assert!(
            engine.body(damped).unwrap().angular_velocity.length()
                < engine.body(undamped).unwrap().angular_velocity.length() * 0.5
        );

        // apply_force, apply_force_at_point, and apply_torque accelerate dynamic body.
        let spinner = engine.add_body(BodyDesc::dynamic_box(
            Vec3::new(0.0, 8.0, 0.0),
            Vec3::splat(0.5),
            1.0,
        ));
        assert!(engine.apply_force(spinner, Vec3::new(10.0, 0.0, 0.0)));
        assert!(engine.apply_force_at_point(
            spinner,
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(0.5, 8.0, 0.0),
        ));
        assert!(engine.apply_torque(spinner, Vec3::new(0.0, 8.0, 0.0)));
        engine.step(1.0 / 60.0);
        let s = engine.body(spinner).unwrap();
        assert!(s.linear_velocity.x > 0.05 && s.linear_velocity.y > 0.02);
        assert!(s.angular_velocity.y > 0.05 && s.angular_velocity.z.abs() > 0.01);
    }
}
