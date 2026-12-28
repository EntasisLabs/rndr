//! Rigid-body physics, BVH broadphase, impulse contact solver, and ray/sphere sweep queries.

use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::Scene3d;

/// Baumgarte positional stabilization factor applied during contact solving.
const BAUMGARTE_BETA: f32 = 0.2;
/// Penetration allowance before Baumgarte positional correction activates.
const BAUMGARTE_SLOP: f32 = 0.005;
/// Minimum normal approach speed required before restitution bounce activates.
const RESTITUTION_THRESHOLD: f32 = 1.0;

/// Normalizes a quaternion, returning [`Quat::IDENTITY`] for degenerate or non-finite inputs.
#[inline]
fn normalize_quat(q: Quat) -> Quat {
    let len_sq = q.length_squared();
    if len_sq.is_finite() && len_sq > 1e-12 {
        q / len_sq.sqrt()
    } else {
        Quat::IDENTITY
    }
}

/// Normalizes a vector, returning `fallback` when degenerate or non-finite.
#[inline]
fn normalize_or(v: Vec3, fallback: Vec3) -> Vec3 {
    let len_sq = v.length_squared();
    if len_sq.is_finite() && len_sq > 1e-12 {
        v / len_sq.sqrt()
    } else {
        fallback
    }
}

/// Returns an orthonormal tangent pair `(t1, t2)` perpendicular to unit vector `n`.
#[inline]
fn tangent_basis(n: Vec3) -> (Vec3, Vec3) {
    let seed = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let t1 = normalize_or(n.cross(seed), Vec3::Z);
    let t2 = n.cross(t1);
    (t1, t2)
}

/// Unique handle identifying a [`RigidBody`] inside a [`PhysicsWorld`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BodyId(
    /// Zero-based index of the rigid body inside [`PhysicsWorld`].
    pub usize,
);

/// Simulation motion category of a [`RigidBody`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyKind {
    /// Immovable collider with infinite mass and inertia.
    Static,
    /// Fully simulated rigid body responding to gravity, forces, and contact impulses.
    #[default]
    Dynamic,
    /// User-controlled body with infinite solver mass that advances by its own velocity.
    Kinematic,
}

/// Geometric collision shape attached to a [`RigidBody`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColliderShape {
    /// Sphere centered at the body origin with half-width `extent`.
    Sphere {
        /// Half-width (distance from center to surface) of the sphere.
        extent: f32,
    },
    /// Oriented box centered at the body origin with local half-extents along X, Y, and Z.
    Box {
        /// Half-size of the box along its local X, Y, and Z axes.
        half_extents: Vec3,
    },
    /// Capsule aligned along the local Y axis with segment half-height and spherical cap `extent`.
    Capsule {
        /// Half-length of the inner line segment along local Y.
        half_height: f32,
        /// Spherical half-width around the inner line segment.
        extent: f32,
    },
}

/// Axis-aligned bounding box used for broadphase spatial partitioning and queries.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhysicsAabb {
    /// Minimum corner along X, Y, and Z.
    pub min: Vec3,
    /// Maximum corner along X, Y, and Z.
    pub max: Vec3,
}

impl PhysicsAabb {
    /// Creates an AABB from explicit minimum and maximum corners.
    #[inline]
    pub const fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    /// Returns `true` if this AABB overlaps `other` on all three axes (inclusive of touching faces).
    #[inline]
    pub fn intersects(&self, other: Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
            && self.min.z <= other.max.z
            && self.max.z >= other.min.z
    }

    /// Tests a ray `(origin, inv_dir)` up to `max_dist` against this AABB using the slab method.
    ///
    /// Returns the entry distance `t` in `[0.0, max_dist]` if hit (or `0.0` if `origin` starts inside).
    #[inline]
    pub fn ray_intersect(&self, origin: Vec3, inv_dir: Vec3, max_dist: f32) -> Option<f32> {
        if !max_dist.is_finite() || max_dist < 0.0 {
            return None;
        }
        let mut tmin = 0.0_f32;
        let mut tmax = max_dist;

        for axis in 0..3 {
            let inv = inv_dir[axis];
            if inv.is_finite() {
                let t0 = (self.min[axis] - origin[axis]) * inv;
                let t1 = (self.max[axis] - origin[axis]) * inv;
                let (lo, hi) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
                tmin = tmin.max(lo);
                tmax = tmax.min(hi);
                if tmin > tmax {
                    return None;
                }
            } else if origin[axis] < self.min[axis] || origin[axis] > self.max[axis] {
                return None;
            }
        }

        (tmax >= tmin).then_some(tmin)
    }

    /// Returns a copy of this AABB expanded outward on every face by `margin`.
    #[inline]
    pub fn expand(&self, margin: f32) -> Self {
        let delta = Vec3::splat(margin);
        Self {
            min: self.min - delta,
            max: self.max + delta,
        }
    }

    /// Returns the smallest AABB enclosing both `self` and `other`.
    #[inline]
    pub fn union(&self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// Returns the geometric center point of this AABB.
    #[inline]
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
}

/// Result of a raycast or swept sphere-cast against a [`PhysicsWorld`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RayHit {
    /// Body struck by the query.
    pub body: BodyId,
    /// Travel distance from the query origin to the impact.
    pub distance: f32,
    /// World-space contact point on the struck body's surface.
    pub point: Vec3,
    /// Unit outward surface normal at the contact point.
    pub normal: Vec3,
}

/// Rigid body state, material parameters, and attached [`ColliderShape`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RigidBody {
    /// Static, dynamic, or kinematic motion mode.
    pub kind: BodyKind,
    /// Collision geometry of this body.
    pub shape: ColliderShape,
    /// World-space center of mass position.
    pub position: Vec3,
    /// World-space unit orientation quaternion.
    pub rotation: Quat,
    /// Linear velocity in world units per second.
    pub linear_velocity: Vec3,
    /// Angular velocity in world-space radians per second.
    pub angular_velocity: Vec3,
    /// Mass in kilograms (ignored for static and kinematic bodies).
    pub mass: f32,
    /// Coefficient of restitution (`0.0` inelastic to `1.0` perfectly elastic).
    pub restitution: f32,
    /// Coulomb surface friction coefficient (`>= 0.0`).
    pub friction: f32,
    /// Exponential linear velocity damping rate per second.
    pub linear_damping: f32,
    /// Exponential angular velocity damping rate per second.
    pub angular_damping: f32,
    /// Multiplier applied to [`PhysicsWorld::gravity`].
    pub gravity_scale: f32,
    /// When `true`, skips integration until woken by an impulse, force, or active contact.
    pub sleeping: bool,
    /// Application-defined metadata tag preserved alongside the body.
    pub user_tag: u64,
}

impl RigidBody {
    /// Creates a dynamic sphere rigid body at `pos` with half-width `extent` and `mass`.
    pub fn dynamic_sphere(pos: Vec3, extent: f32, mass: f32) -> Self {
        Self::new_dynamic(
            pos,
            ColliderShape::Sphere {
                extent: extent.abs(),
            },
            mass,
        )
    }

    /// Creates a dynamic box rigid body at `pos` with local `half_extents` and `mass`.
    pub fn dynamic_box(pos: Vec3, half_extents: Vec3, mass: f32) -> Self {
        Self::new_dynamic(
            pos,
            ColliderShape::Box {
                half_extents: half_extents.abs(),
            },
            mass,
        )
    }

    /// Creates a dynamic capsule rigid body at `pos` with `half_height`, spherical `extent`, and `mass`.
    pub fn dynamic_capsule(pos: Vec3, half_height: f32, extent: f32, mass: f32) -> Self {
        Self::new_dynamic(
            pos,
            ColliderShape::Capsule {
                half_height: half_height.abs(),
                extent: extent.abs(),
            },
            mass,
        )
    }

    /// Creates a static box collider at `pos` with local `half_extents`.
    pub fn static_box(pos: Vec3, half_extents: Vec3) -> Self {
        Self::new_static(
            pos,
            ColliderShape::Box {
                half_extents: half_extents.abs(),
            },
        )
    }

    /// Creates a static sphere collider at `pos` with half-width `extent`.
    pub fn static_sphere(pos: Vec3, extent: f32) -> Self {
        Self::new_static(
            pos,
            ColliderShape::Sphere {
                extent: extent.abs(),
            },
        )
    }

    fn new_dynamic(position: Vec3, shape: ColliderShape, mass: f32) -> Self {
        Self {
            kind: BodyKind::Dynamic,
            shape,
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass: if mass.is_finite() { mass.max(0.0) } else { 1.0 },
            restitution: 0.2,
            friction: 0.5,
            linear_damping: 0.0,
            angular_damping: 0.02,
            gravity_scale: 1.0,
            sleeping: false,
            user_tag: 0,
        }
    }

    fn new_static(position: Vec3, shape: ColliderShape) -> Self {
        Self {
            kind: BodyKind::Static,
            shape,
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass: 0.0,
            restitution: 0.2,
            friction: 0.5,
            linear_damping: 0.0,
            angular_damping: 0.0,
            gravity_scale: 0.0,
            sleeping: false,
            user_tag: 0,
        }
    }

    /// Computes the tight world-space [`PhysicsAabb`] enclosing this body's shape.
    pub fn world_aabb(&self) -> PhysicsAabb {
        match self.shape {
            ColliderShape::Sphere { extent } => {
                let ext = Vec3::splat(extent.abs());
                PhysicsAabb::new(self.position - ext, self.position + ext)
            }
            ColliderShape::Box { half_extents } => {
                let rot = Mat3::from_quat(normalize_quat(self.rotation));
                let abs_rot = Mat3::from_cols(rot.x_axis.abs(), rot.y_axis.abs(), rot.z_axis.abs());
                let ext = abs_rot * half_extents.abs();
                PhysicsAabb::new(self.position - ext, self.position + ext)
            }
            ColliderShape::Capsule {
                half_height,
                extent,
            } => {
                let hh = half_height.abs();
                let ext = Vec3::splat(extent.abs());
                let up = normalize_quat(self.rotation) * Vec3::Y;
                let p0 = self.position - up * hh;
                let p1 = self.position + up * hh;
                PhysicsAabb::new(p0.min(p1) - ext, p0.max(p1) + ext)
            }
        }
    }

    /// Returns the inverse mass (`0.0` for static, kinematic, or non-positive-mass bodies).
    #[inline]
    pub fn inv_mass(&self) -> f32 {
        if self.kind == BodyKind::Dynamic && self.mass.is_finite() && self.mass > 1e-8 {
            1.0 / self.mass
        } else {
            0.0
        }
    }

    /// Returns the world-space inverse inertia tensor (`Mat3::ZERO` for static or kinematic bodies).
    pub fn world_inv_inertia(&self) -> Mat3 {
        if self.inv_mass() == 0.0 {
            return Mat3::ZERO;
        }
        let m = self.mass;
        let local_inertia = match self.shape {
            ColliderShape::Sphere { extent } => {
                let e = extent.abs().max(1e-4);
                let i = 0.4 * m * e * e;
                Vec3::splat(i)
            }
            ColliderShape::Box { half_extents } => {
                let h = half_extents.abs().max(Vec3::splat(1e-4));
                let scale = m / 3.0;
                Vec3::new(
                    scale * (h.y * h.y + h.z * h.z),
                    scale * (h.x * h.x + h.z * h.z),
                    scale * (h.x * h.x + h.y * h.y),
                )
            }
            ColliderShape::Capsule {
                half_height,
                extent,
            } => {
                let hh = half_height.abs();
                let e = extent.abs().max(1e-4);
                let cyl_height = 2.0 * hh;
                let vol_cyl = std::f32::consts::PI * e * e * cyl_height;
                let vol_sph = (4.0 / 3.0) * std::f32::consts::PI * e * e * e;
                let vol_total = (vol_cyl + vol_sph).max(1e-12);
                let m_cyl = m * (vol_cyl / vol_total);
                let m_sph = m * (vol_sph / vol_total);
                let iy = 0.5 * m_cyl * e * e + 0.4 * m_sph * e * e;
                let i_perp = m_cyl * (cyl_height * cyl_height / 12.0 + 0.25 * e * e)
                    + m_sph * (0.4 * e * e + hh * hh + 0.75 * e * hh);
                Vec3::new(i_perp, iy, i_perp)
            }
        };

        let inv_diag = Vec3::new(
            1.0 / local_inertia.x.max(1e-6),
            1.0 / local_inertia.y.max(1e-6),
            1.0 / local_inertia.z.max(1e-6),
        );
        let rot = Mat3::from_quat(normalize_quat(self.rotation));
        rot * Mat3::from_diagonal(inv_diag) * rot.transpose()
    }
}

/// Internal node of [`PhysicsBvh`].
#[derive(Clone, Copy, Debug)]
struct BvhNode {
    bounds: PhysicsAabb,
    kind: BvhNodeKind,
}

#[derive(Clone, Copy, Debug)]
enum BvhNodeKind {
    Leaf { body: BodyId },
    Internal { left: usize, right: usize },
}

/// Median-split bounding volume hierarchy (AABB tree) for fast broadphase culling and queries.
#[derive(Clone, Debug, Default)]
pub struct PhysicsBvh {
    nodes: Vec<BvhNode>,
    root: Option<usize>,
}

impl PhysicsBvh {
    /// Builds a median-split AABB tree over `entries`.
    pub fn build(entries: &[(BodyId, PhysicsAabb)]) -> Self {
        if entries.is_empty() {
            return Self::default();
        }
        let mut items = entries.to_vec();
        let mut nodes = Vec::with_capacity(entries.len() * 2 - 1);
        let root = Self::build_recursive(&mut items, &mut nodes);
        Self {
            nodes,
            root: Some(root),
        }
    }

    fn build_recursive(items: &mut [(BodyId, PhysicsAabb)], nodes: &mut Vec<BvhNode>) -> usize {
        if items.len() == 1 {
            let idx = nodes.len();
            nodes.push(BvhNode {
                bounds: items[0].1,
                kind: BvhNodeKind::Leaf { body: items[0].0 },
            });
            return idx;
        }

        let mut bounds = items[0].1;
        let c0 = bounds.center();
        let mut cmin = c0;
        let mut cmax = c0;
        for &(_, aabb) in &items[1..] {
            bounds = bounds.union(aabb);
            let c = aabb.center();
            cmin = cmin.min(c);
            cmax = cmax.max(c);
        }

        let extent = cmax - cmin;
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };

        let mid = items.len() / 2;
        items.select_nth_unstable_by(mid, |a, b| {
            a.1.center()[axis].total_cmp(&b.1.center()[axis])
        });

        let node_idx = nodes.len();
        nodes.push(BvhNode {
            bounds,
            kind: BvhNodeKind::Internal { left: 0, right: 0 },
        });
        let (left_slice, right_slice) = items.split_at_mut(mid);
        let left = Self::build_recursive(left_slice, nodes);
        let right = Self::build_recursive(right_slice, nodes);
        nodes[node_idx].kind = BvhNodeKind::Internal { left, right };
        node_idx
    }

    /// Appends every [`BodyId`] whose AABB intersects `query` into `out`.
    pub fn query_aabb(&self, query: PhysicsAabb, out: &mut Vec<BodyId>) {
        let Some(root) = self.root else {
            return;
        };
        let mut stack = Vec::with_capacity(32);
        stack.push(root);
        while let Some(idx) = stack.pop() {
            let node = self.nodes[idx];
            if !node.bounds.intersects(query) {
                continue;
            }
            match node.kind {
                BvhNodeKind::Leaf { body } => out.push(body),
                BvhNodeKind::Internal { left, right } => {
                    stack.push(right);
                    stack.push(left);
                }
            }
        }
    }

    /// Appends every [`BodyId`] whose AABB is intersected by the ray `(origin, dir)` within `max_dist`.
    pub fn raycast_candidates(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_dist: f32,
        out: &mut Vec<BodyId>,
    ) {
        self.raycast_inflated_candidates(origin, dir, 0.0, max_dist, out);
    }

    /// Internal helper that tests rays against BVH node bounds expanded by `margin` (for sphere casts).
    fn raycast_inflated_candidates(
        &self,
        origin: Vec3,
        dir: Vec3,
        margin: f32,
        max_dist: f32,
        out: &mut Vec<BodyId>,
    ) {
        let Some(root) = self.root else {
            return;
        };
        let len_sq = dir.length_squared();
        if !len_sq.is_finite() || len_sq <= 1e-12 || !max_dist.is_finite() || max_dist < 0.0 {
            return;
        }
        let unit_dir = dir / len_sq.sqrt();
        let inv_dir = Vec3::new(1.0 / unit_dir.x, 1.0 / unit_dir.y, 1.0 / unit_dir.z);
        let inflate = margin.abs();

        let mut stack = Vec::with_capacity(32);
        stack.push(root);
        while let Some(idx) = stack.pop() {
            let node = self.nodes[idx];
            let bounds = if inflate > 0.0 {
                node.bounds.expand(inflate)
            } else {
                node.bounds
            };
            if bounds.ray_intersect(origin, inv_dir, max_dist).is_none() {
                continue;
            }
            match node.kind {
                BvhNodeKind::Leaf { body } => out.push(body),
                BvhNodeKind::Internal { left, right } => {
                    stack.push(right);
                    stack.push(left);
                }
            }
        }
    }
}

/// Raw contact point generated by narrowphase collision detection.
///
/// Convention: `normal` is unit-length pointing from `body_b` (or the floor) toward `body_a`.
#[derive(Clone, Copy, Debug)]
struct Contact {
    body_a: usize,
    body_b: Option<usize>,
    point: Vec3,
    normal: Vec3,
    penetration: f32,
}

/// Precomputed per-contact state for the sequential-impulse solver.
#[derive(Clone, Copy, Debug)]
struct SolverContact {
    body_a: usize,
    body_b: Option<usize>,
    r_a: Vec3,
    r_b: Vec3,
    normal: Vec3,
    tangent1: Vec3,
    tangent2: Vec3,
    inv_m_a: f32,
    inv_m_b: f32,
    inv_i_a: Mat3,
    inv_i_b: Mat3,
    mass_n: f32,
    mass_t1: f32,
    mass_t2: f32,
    target_vn: f32,
    friction: f32,
    jn_acc: f32,
    jt1_acc: f32,
    jt2_acc: f32,
}

/// Rigid-body simulation world with BVH broadphase, narrowphase contact manifolds,
/// sequential-impulse contact solver, and spatial ray/sphere queries.
#[derive(Clone, Debug)]
pub struct PhysicsWorld {
    /// Constant world-space gravitational acceleration (default `(0.0, -9.81, 0.0)`).
    pub gravity: Vec3,
    /// Optional infinite horizontal floor plane at `y = floor_y` (default `Some(0.0)`).
    pub floor_y: Option<f32>,
    /// Number of sequential-impulse solver iterations per substep (default `8`).
    pub solver_iterations: usize,
    /// Number of fixed sub-integrations per [`Self::step`] call (default `4`).
    pub substeps: u32,
    bodies: Vec<RigidBody>,
    force_accum: Vec<Vec3>,
    torque_accum: Vec<Vec3>,
    bvh: PhysicsBvh,
    bvh_dirty: bool,
}

impl Default for PhysicsWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicsWorld {
    /// Creates an empty physics world with Earth gravity, a floor at `y = 0.0`,
    /// `8` solver iterations, and `4` substeps per step.
    pub fn new() -> Self {
        Self {
            gravity: Vec3::new(0.0, -9.81, 0.0),
            floor_y: Some(0.0),
            solver_iterations: 8,
            substeps: 4,
            bodies: Vec::new(),
            force_accum: Vec::new(),
            torque_accum: Vec::new(),
            bvh: PhysicsBvh::default(),
            bvh_dirty: false,
        }
    }

    /// Inserts `body` into the world and returns its [`BodyId`].
    pub fn add_body(&mut self, mut body: RigidBody) -> BodyId {
        body.rotation = normalize_quat(body.rotation);
        let id = BodyId(self.bodies.len());
        self.bodies.push(body);
        self.force_accum.push(Vec3::ZERO);
        self.torque_accum.push(Vec3::ZERO);
        self.bvh_dirty = true;
        id
    }

    /// Returns a shared reference to the rigid body identified by `id`.
    #[inline]
    pub fn body(&self, id: BodyId) -> Option<&RigidBody> {
        self.bodies.get(id.0)
    }

    /// Returns a mutable reference to the rigid body identified by `id`.
    #[inline]
    pub fn body_mut(&mut self, id: BodyId) -> Option<&mut RigidBody> {
        self.bvh_dirty = true;
        self.bodies.get_mut(id.0)
    }

    /// Returns the total number of rigid bodies in this world.
    #[inline]
    pub fn body_count(&self) -> usize {
        self.bodies.len()
    }

    /// Accumulates a world-space force on `id` to be integrated during the next [`Self::step`].
    pub fn apply_force(&mut self, id: BodyId, force: Vec3) {
        if let Some(body) = self.bodies.get_mut(id.0) {
            if body.kind == BodyKind::Dynamic && force.is_finite() {
                self.force_accum[id.0] += force;
                if force.length_squared() > 0.0 {
                    body.sleeping = false;
                }
            }
        }
    }

    /// Applies an instantaneous linear impulse to the center of mass of `id`.
    pub fn apply_impulse(&mut self, id: BodyId, impulse: Vec3) {
        if let Some(body) = self.bodies.get_mut(id.0) {
            let inv_m = body.inv_mass();
            if inv_m > 0.0 && impulse.is_finite() {
                body.linear_velocity += impulse * inv_m;
                if impulse.length_squared() > 0.0 {
                    body.sleeping = false;
                }
            }
        }
    }

    /// Applies an instantaneous world-space impulse at `world_point`, updating linear and angular velocity.
    pub fn apply_impulse_at(&mut self, id: BodyId, impulse: Vec3, world_point: Vec3) {
        if let Some(body) = self.bodies.get_mut(id.0) {
            let inv_m = body.inv_mass();
            if inv_m > 0.0 && impulse.is_finite() && world_point.is_finite() {
                let r = world_point - body.position;
                let inv_i = body.world_inv_inertia();
                body.linear_velocity += impulse * inv_m;
                body.angular_velocity += inv_i * r.cross(impulse);
                if impulse.length_squared() > 0.0 {
                    body.sleeping = false;
                }
            }
        }
    }

    /// Accumulates a world-space torque on `id` to be integrated during the next [`Self::step`].
    pub fn apply_torque(&mut self, id: BodyId, torque: Vec3) {
        if let Some(body) = self.bodies.get_mut(id.0) {
            if body.kind == BodyKind::Dynamic && torque.is_finite() {
                self.torque_accum[id.0] += torque;
                if torque.length_squared() > 0.0 {
                    body.sleeping = false;
                }
            }
        }
    }

    /// Advances the simulation forward by `dt` seconds across [`Self::substeps`] sub-integrations.
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            self.clear_accumulators();
            return;
        }

        let steps = self.substeps.max(1);
        let sub_dt = dt / steps as f32;
        let count = self.bodies.len();
        let mut entries = Vec::with_capacity(count);
        let mut candidates = Vec::new();
        let mut contacts = Vec::new();
        let mut solver_contacts = Vec::new();

        for _ in 0..steps {
            // 1. Integrate linear and angular velocities (gravity, accumulated forces/torques, damping).
            for i in 0..count {
                let body = &mut self.bodies[i];
                if body.kind != BodyKind::Dynamic || body.sleeping {
                    continue;
                }
                let inv_m = body.inv_mass();
                if inv_m == 0.0 {
                    continue;
                }
                let accel = self.gravity * body.gravity_scale + self.force_accum[i] * inv_m;
                body.linear_velocity += accel * sub_dt;

                let torque = self.torque_accum[i];
                if torque.length_squared() > 0.0 {
                    let inv_i = body.world_inv_inertia();
                    body.angular_velocity += (inv_i * torque) * sub_dt;
                }

                if body.linear_damping > 0.0 {
                    body.linear_velocity *= (-body.linear_damping * sub_dt).exp();
                }
                if body.angular_damping > 0.0 {
                    body.angular_velocity *= (-body.angular_damping * sub_dt).exp();
                }
            }

            // 2. Build BVH over current world-space AABBs.
            entries.clear();
            for (i, body) in self.bodies.iter().enumerate() {
                entries.push((BodyId(i), body.world_aabb()));
            }
            let bvh = PhysicsBvh::build(&entries);

            // 3. Narrowphase contact detection.
            contacts.clear();
            if let Some(floor_y) = self.floor_y {
                for (i, body) in self.bodies.iter().enumerate() {
                    if body.kind != BodyKind::Dynamic || body.sleeping {
                        continue;
                    }
                    if entries[i].1.min.y <= floor_y {
                        detect_floor_contacts(i, body, floor_y, &mut contacts);
                    }
                }
            }

            for i in 0..count {
                candidates.clear();
                bvh.query_aabb(entries[i].1, &mut candidates);
                for &BodyId(j) in &candidates {
                    if i >= j {
                        continue;
                    }
                    let body_a = self.bodies[i];
                    let body_b = self.bodies[j];
                    if body_a.kind != BodyKind::Dynamic && body_b.kind != BodyKind::Dynamic {
                        continue;
                    }
                    let a_inactive = body_a.kind != BodyKind::Dynamic || body_a.sleeping;
                    let b_inactive = body_b.kind != BodyKind::Dynamic || body_b.sleeping;
                    if a_inactive && b_inactive {
                        continue;
                    }
                    let before = contacts.len();
                    detect_pair_contacts(i, &body_a, j, &body_b, &mut contacts);
                    if contacts.len() > before {
                        if body_a.kind == BodyKind::Dynamic && body_a.sleeping {
                            self.bodies[i].sleeping = false;
                        }
                        if body_b.kind == BodyKind::Dynamic && body_b.sleeping {
                            self.bodies[j].sleeping = false;
                        }
                    }
                }
            }

            // 4. Prepare sequential-impulse constraints and iterate solver.
            solver_contacts.clear();
            for &c in &contacts {
                if let Some(sc) = prepare_solver_contact(&self.bodies, c, sub_dt) {
                    solver_contacts.push(sc);
                }
            }

            for _ in 0..self.solver_iterations {
                for sc in &mut solver_contacts {
                    solve_contact_iteration(&mut self.bodies, sc);
                }
            }

            // 5. Integrate positions and quaternion orientations.
            for body in &mut self.bodies {
                if body.kind == BodyKind::Static
                    || (body.kind == BodyKind::Dynamic && body.sleeping)
                {
                    continue;
                }
                body.position += body.linear_velocity * sub_dt;
                let w = body.angular_velocity;
                if w.length_squared() > 0.0 {
                    let wq = Quat::from_xyzw(w.x, w.y, w.z, 0.0);
                    let dq = wq * body.rotation;
                    body.rotation = normalize_quat(Quat::from_xyzw(
                        body.rotation.x + 0.5 * dq.x * sub_dt,
                        body.rotation.y + 0.5 * dq.y * sub_dt,
                        body.rotation.z + 0.5 * dq.z * sub_dt,
                        body.rotation.w + 0.5 * dq.w * sub_dt,
                    ));
                }
            }
        }

        self.clear_accumulators();

        // Refresh cached BVH with post-step transforms for immediate spatial queries.
        entries.clear();
        for (i, body) in self.bodies.iter().enumerate() {
            entries.push((BodyId(i), body.world_aabb()));
        }
        self.bvh = PhysicsBvh::build(&entries);
        self.bvh_dirty = false;
    }

    fn clear_accumulators(&mut self) {
        self.force_accum.fill(Vec3::ZERO);
        self.torque_accum.fill(Vec3::ZERO);
    }

    fn build_fresh_bvh(&self) -> PhysicsBvh {
        let entries: Vec<(BodyId, PhysicsAabb)> = self
            .bodies
            .iter()
            .enumerate()
            .map(|(i, body)| (BodyId(i), body.world_aabb()))
            .collect();
        PhysicsBvh::build(&entries)
    }

    /// Casts a ray from `origin` along `direction` up to `max_dist`, returning the nearest [`RayHit`].
    pub fn raycast(&self, origin: Vec3, direction: Vec3, max_dist: f32) -> Option<RayHit> {
        let len_sq = direction.length_squared();
        if !len_sq.is_finite() || len_sq <= 1e-12 || !max_dist.is_finite() || max_dist < 0.0 {
            return None;
        }
        let dir = direction / len_sq.sqrt();

        let temp_bvh;
        let bvh = if self.bvh_dirty {
            temp_bvh = self.build_fresh_bvh();
            &temp_bvh
        } else {
            &self.bvh
        };

        let mut candidates = Vec::new();
        bvh.raycast_candidates(origin, dir, max_dist, &mut candidates);

        let mut best: Option<RayHit> = None;
        let mut best_dist = max_dist;
        for id in candidates {
            let body = &self.bodies[id.0];
            if let Some((dist, normal)) = ray_vs_body(origin, dir, best_dist, body) {
                if dist <= best_dist {
                    best_dist = dist;
                    best = Some(RayHit {
                        body: id,
                        distance: dist,
                        point: origin + dir * dist,
                        normal,
                    });
                }
            }
        }
        best
    }

    /// Sweeps a sphere of half-width `extent` from `origin` along `direction` up to `max_dist`,
    /// returning the nearest [`RayHit`].
    pub fn sphere_cast(
        &self,
        origin: Vec3,
        direction: Vec3,
        extent: f32,
        max_dist: f32,
    ) -> Option<RayHit> {
        let sweep_extent = extent.abs();
        if !sweep_extent.is_finite() || sweep_extent <= 1e-6 {
            return self.raycast(origin, direction, max_dist);
        }
        let len_sq = direction.length_squared();
        if !len_sq.is_finite() || len_sq <= 1e-12 || !max_dist.is_finite() || max_dist < 0.0 {
            return None;
        }
        let dir = direction / len_sq.sqrt();

        let temp_bvh;
        let bvh = if self.bvh_dirty {
            temp_bvh = self.build_fresh_bvh();
            &temp_bvh
        } else {
            &self.bvh
        };

        let mut candidates = Vec::new();
        bvh.raycast_inflated_candidates(origin, dir, sweep_extent, max_dist, &mut candidates);

        let mut best: Option<RayHit> = None;
        let mut best_dist = max_dist;
        for id in candidates {
            let body = &self.bodies[id.0];
            if let Some((dist, normal)) =
                sphere_cast_vs_body(origin, dir, sweep_extent, best_dist, body)
            {
                if dist <= best_dist {
                    best_dist = dist;
                    let center_at_hit = origin + dir * dist;
                    best = Some(RayHit {
                        body: id,
                        distance: dist,
                        point: center_at_hit - normal * sweep_extent,
                        normal,
                    });
                }
            }
        }
        best
    }

    /// Returns all [`BodyId`]s whose world-space AABBs intersect `aabb`.
    pub fn query_aabb(&self, aabb: PhysicsAabb) -> Vec<BodyId> {
        let temp_bvh;
        let bvh = if self.bvh_dirty {
            temp_bvh = self.build_fresh_bvh();
            &temp_bvh
        } else {
            &self.bvh
        };

        let mut out = Vec::new();
        bvh.query_aabb(aabb, &mut out);
        out
    }

    /// Copies rigid body transforms (`position` and `rotation`) into matching [`Scene3d::cubes`].
    pub fn sync_to_scene(&self, scene: &mut Scene3d, mapping: &[(BodyId, usize)]) {
        for &(body_id, cube_idx) in mapping {
            if let (Some(body), Some(cube)) = (self.body(body_id), scene.cubes.get_mut(cube_idx)) {
                cube.position = body.position;
                cube.rotation = body.rotation;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Sequential-impulse contact solver helpers
// ---------------------------------------------------------------------------

fn prepare_solver_contact(
    bodies: &[RigidBody],
    contact: Contact,
    sub_dt: f32,
) -> Option<SolverContact> {
    let a = &bodies[contact.body_a];
    let inv_m_a = a.inv_mass();
    let inv_i_a = a.world_inv_inertia();
    let r_a = contact.point - a.position;
    let v_a = a.linear_velocity + a.angular_velocity.cross(r_a);

    let (inv_m_b, inv_i_b, r_b, v_b, restitution, friction) = match contact.body_b {
        Some(idx_b) => {
            let b = &bodies[idx_b];
            let r_b = contact.point - b.position;
            let v_b = b.linear_velocity + b.angular_velocity.cross(r_b);
            (
                b.inv_mass(),
                b.world_inv_inertia(),
                r_b,
                v_b,
                a.restitution.max(b.restitution).clamp(0.0, 1.0),
                (a.friction.max(0.0) * b.friction.max(0.0)).sqrt(),
            )
        }
        None => (
            0.0,
            Mat3::ZERO,
            Vec3::ZERO,
            Vec3::ZERO,
            a.restitution.clamp(0.0, 1.0),
            a.friction.max(0.0),
        ),
    };

    if inv_m_a == 0.0 && inv_m_b == 0.0 {
        return None;
    }

    let n = contact.normal;
    let (tangent1, tangent2) = tangent_basis(n);

    let eff_mass = |axis: Vec3| -> f32 {
        let ra_x = r_a.cross(axis);
        let rb_x = r_b.cross(axis);
        let k = inv_m_a + inv_m_b + ra_x.dot(inv_i_a * ra_x) + rb_x.dot(inv_i_b * rb_x);
        if k > 1e-12 {
            1.0 / k
        } else {
            0.0
        }
    };

    let mass_n = eff_mass(n);
    if mass_n == 0.0 {
        return None;
    }
    let mass_t1 = eff_mass(tangent1);
    let mass_t2 = eff_mass(tangent2);

    let v_rel = v_a - v_b;
    let vn0 = v_rel.dot(n);
    let v_bounce = if vn0 < -RESTITUTION_THRESHOLD {
        -restitution * vn0
    } else {
        0.0
    };
    let baumgarte = (BAUMGARTE_BETA / sub_dt) * (contact.penetration - BAUMGARTE_SLOP).max(0.0);
    let target_vn = v_bounce.max(baumgarte);

    Some(SolverContact {
        body_a: contact.body_a,
        body_b: contact.body_b,
        r_a,
        r_b,
        normal: n,
        tangent1,
        tangent2,
        inv_m_a,
        inv_m_b,
        inv_i_a,
        inv_i_b,
        mass_n,
        mass_t1,
        mass_t2,
        target_vn,
        friction,
        jn_acc: 0.0,
        jt1_acc: 0.0,
        jt2_acc: 0.0,
    })
}

fn apply_contact_impulse(bodies: &mut [RigidBody], sc: &SolverContact, impulse: Vec3) {
    if sc.inv_m_a > 0.0 {
        let a = &mut bodies[sc.body_a];
        a.linear_velocity += impulse * sc.inv_m_a;
        a.angular_velocity += sc.inv_i_a * sc.r_a.cross(impulse);
    }
    if let Some(idx_b) = sc.body_b {
        if sc.inv_m_b > 0.0 {
            let b = &mut bodies[idx_b];
            b.linear_velocity -= impulse * sc.inv_m_b;
            b.angular_velocity -= sc.inv_i_b * sc.r_b.cross(impulse);
        }
    }
}

fn contact_relative_velocity(bodies: &[RigidBody], sc: &SolverContact) -> Vec3 {
    let a = &bodies[sc.body_a];
    let v_a = a.linear_velocity + a.angular_velocity.cross(sc.r_a);
    let v_b = match sc.body_b {
        Some(idx_b) => {
            let b = &bodies[idx_b];
            b.linear_velocity + b.angular_velocity.cross(sc.r_b)
        }
        None => Vec3::ZERO,
    };
    v_a - v_b
}

fn solve_contact_iteration(bodies: &mut [RigidBody], sc: &mut SolverContact) {
    // Normal impulse with accumulated clamping (jn_acc >= 0).
    let v_rel = contact_relative_velocity(bodies, sc);
    let vn = v_rel.dot(sc.normal);
    let delta_jn = (sc.target_vn - vn) * sc.mass_n;
    let old_jn = sc.jn_acc;
    sc.jn_acc = (old_jn + delta_jn).max(0.0);
    let applied_jn = sc.jn_acc - old_jn;
    if applied_jn != 0.0 {
        apply_contact_impulse(bodies, sc, sc.normal * applied_jn);
    }

    // Tangential Coulomb friction impulse clamped to the isotropic friction cone |jt| <= mu * jn.
    if sc.friction > 0.0 && sc.jn_acc > 0.0 {
        let v_rel = contact_relative_velocity(bodies, sc);
        let vt1 = v_rel.dot(sc.tangent1);
        let vt2 = v_rel.dot(sc.tangent2);
        let mut new_jt1 = sc.jt1_acc - vt1 * sc.mass_t1;
        let mut new_jt2 = sc.jt2_acc - vt2 * sc.mass_t2;
        let max_jt = sc.friction * sc.jn_acc;
        let mag = new_jt1.hypot(new_jt2);
        if mag > max_jt && mag > 1e-12 {
            let scale = max_jt / mag;
            new_jt1 *= scale;
            new_jt2 *= scale;
        }
        let applied_jt1 = new_jt1 - sc.jt1_acc;
        let applied_jt2 = new_jt2 - sc.jt2_acc;
        sc.jt1_acc = new_jt1;
        sc.jt2_acc = new_jt2;
        let impulse = sc.tangent1 * applied_jt1 + sc.tangent2 * applied_jt2;
        if impulse.length_squared() > 0.0 {
            apply_contact_impulse(bodies, sc, impulse);
        }
    }
}

// ---------------------------------------------------------------------------
// Narrowphase collision detection
// ---------------------------------------------------------------------------

fn detect_floor_contacts(body_idx: usize, body: &RigidBody, floor_y: f32, out: &mut Vec<Contact>) {
    match body.shape {
        ColliderShape::Sphere { extent } => {
            let e = extent.abs();
            let bottom_y = body.position.y - e;
            let pen = floor_y - bottom_y;
            if pen > 0.0 {
                out.push(Contact {
                    body_a: body_idx,
                    body_b: None,
                    point: Vec3::new(body.position.x, bottom_y, body.position.z),
                    normal: Vec3::Y,
                    penetration: pen,
                });
            }
        }
        ColliderShape::Box { half_extents } => {
            let rot = Mat3::from_quat(normalize_quat(body.rotation));
            let h = half_extents.abs();
            for sx in [-1.0_f32, 1.0] {
                for sy in [-1.0_f32, 1.0] {
                    for sz in [-1.0_f32, 1.0] {
                        let corner = body.position + rot * Vec3::new(sx * h.x, sy * h.y, sz * h.z);
                        let pen = floor_y - corner.y;
                        if pen > 0.0 {
                            out.push(Contact {
                                body_a: body_idx,
                                body_b: None,
                                point: corner,
                                normal: Vec3::Y,
                                penetration: pen,
                            });
                        }
                    }
                }
            }
        }
        ColliderShape::Capsule {
            half_height,
            extent,
        } => {
            let hh = half_height.abs();
            let e = extent.abs();
            let up = normalize_quat(body.rotation) * Vec3::Y;
            let endpoints = [body.position - up * hh, body.position + up * hh];
            for p in endpoints {
                let bottom_y = p.y - e;
                let pen = floor_y - bottom_y;
                if pen > 0.0 {
                    out.push(Contact {
                        body_a: body_idx,
                        body_b: None,
                        point: Vec3::new(p.x, bottom_y, p.z),
                        normal: Vec3::Y,
                        penetration: pen,
                    });
                }
            }
        }
    }
}

fn detect_pair_contacts(
    idx_a: usize,
    a: &RigidBody,
    idx_b: usize,
    b: &RigidBody,
    out: &mut Vec<Contact>,
) {
    match (a.shape, b.shape) {
        (ColliderShape::Sphere { extent: ea }, ColliderShape::Sphere { extent: eb }) => {
            if let Some((point, normal, pen)) =
                sphere_vs_sphere(a.position, ea.abs(), b.position, eb.abs())
            {
                out.push(Contact {
                    body_a: idx_a,
                    body_b: Some(idx_b),
                    point,
                    normal,
                    penetration: pen,
                });
            }
        }
        (ColliderShape::Sphere { extent }, ColliderShape::Box { half_extents }) => {
            if let Some((point, normal, pen)) = sphere_vs_box(
                a.position,
                extent.abs(),
                b.position,
                normalize_quat(b.rotation),
                half_extents.abs(),
            ) {
                out.push(Contact {
                    body_a: idx_a,
                    body_b: Some(idx_b),
                    point,
                    normal,
                    penetration: pen,
                });
            }
        }
        (ColliderShape::Box { half_extents }, ColliderShape::Sphere { extent }) => {
            if let Some((point, normal, pen)) = sphere_vs_box(
                b.position,
                extent.abs(),
                a.position,
                normalize_quat(a.rotation),
                half_extents.abs(),
            ) {
                out.push(Contact {
                    body_a: idx_a,
                    body_b: Some(idx_b),
                    point,
                    normal: -normal,
                    penetration: pen,
                });
            }
        }
        (ColliderShape::Box { half_extents: ha }, ColliderShape::Box { half_extents: hb }) => {
            box_vs_box(
                idx_a,
                a.position,
                normalize_quat(a.rotation),
                ha.abs(),
                idx_b,
                b.position,
                normalize_quat(b.rotation),
                hb.abs(),
                out,
            );
        }
        (
            ColliderShape::Capsule {
                half_height,
                extent: ec,
            },
            ColliderShape::Sphere { extent: es },
        ) => {
            let up = normalize_quat(a.rotation) * Vec3::Y;
            let hh = half_height.abs();
            let closest =
                closest_point_on_segment(a.position - up * hh, a.position + up * hh, b.position);
            if let Some((point, normal, pen)) =
                sphere_vs_sphere(closest, ec.abs(), b.position, es.abs())
            {
                out.push(Contact {
                    body_a: idx_a,
                    body_b: Some(idx_b),
                    point,
                    normal,
                    penetration: pen,
                });
            }
        }
        (
            ColliderShape::Sphere { extent: es },
            ColliderShape::Capsule {
                half_height,
                extent: ec,
            },
        ) => {
            let up = normalize_quat(b.rotation) * Vec3::Y;
            let hh = half_height.abs();
            let closest =
                closest_point_on_segment(b.position - up * hh, b.position + up * hh, a.position);
            if let Some((point, normal, pen)) =
                sphere_vs_sphere(a.position, es.abs(), closest, ec.abs())
            {
                out.push(Contact {
                    body_a: idx_a,
                    body_b: Some(idx_b),
                    point,
                    normal,
                    penetration: pen,
                });
            }
        }
        (
            ColliderShape::Capsule {
                half_height: hha,
                extent: ea,
            },
            ColliderShape::Capsule {
                half_height: hhb,
                extent: eb,
            },
        ) => {
            let up_a = normalize_quat(a.rotation) * Vec3::Y;
            let up_b = normalize_quat(b.rotation) * Vec3::Y;
            let (ca, cb) = closest_points_segment_segment(
                a.position - up_a * hha.abs(),
                a.position + up_a * hha.abs(),
                b.position - up_b * hhb.abs(),
                b.position + up_b * hhb.abs(),
            );
            if let Some((point, normal, pen)) = sphere_vs_sphere(ca, ea.abs(), cb, eb.abs()) {
                out.push(Contact {
                    body_a: idx_a,
                    body_b: Some(idx_b),
                    point,
                    normal,
                    penetration: pen,
                });
            }
        }
        (
            ColliderShape::Capsule {
                half_height,
                extent,
            },
            ColliderShape::Box { half_extents },
        ) => {
            capsule_vs_box(
                idx_a,
                idx_b,
                false,
                a.position,
                normalize_quat(a.rotation),
                half_height.abs(),
                extent.abs(),
                b.position,
                normalize_quat(b.rotation),
                half_extents.abs(),
                out,
            );
        }
        (
            ColliderShape::Box { half_extents },
            ColliderShape::Capsule {
                half_height,
                extent,
            },
        ) => {
            capsule_vs_box(
                idx_a,
                idx_b,
                true,
                b.position,
                normalize_quat(b.rotation),
                half_height.abs(),
                extent.abs(),
                a.position,
                normalize_quat(a.rotation),
                half_extents.abs(),
                out,
            );
        }
    }
}

/// Sphere A vs Sphere B. Returned normal points from B toward A.
fn sphere_vs_sphere(pos_a: Vec3, ext_a: f32, pos_b: Vec3, ext_b: f32) -> Option<(Vec3, Vec3, f32)> {
    let delta = pos_a - pos_b;
    let sum = ext_a + ext_b;
    let dist_sq = delta.length_squared();
    if dist_sq >= sum * sum {
        return None;
    }
    if dist_sq > 1e-12 {
        let dist = dist_sq.sqrt();
        let normal = delta / dist;
        let pen = sum - dist;
        let point = pos_b + normal * (ext_b - 0.5 * pen);
        Some((point, normal, pen))
    } else {
        Some((pos_a, Vec3::Y, sum))
    }
}

/// Sphere (local to box) vs AABB `[-h, +h]`. Returns `(local_point, local_normal_from_box_to_sphere, pen)`.
fn sphere_vs_local_aabb(local_s: Vec3, ext: f32, h: Vec3) -> Option<(Vec3, Vec3, f32)> {
    let closest = local_s.clamp(-h, h);
    let delta = local_s - closest;
    let dist_sq = delta.length_squared();
    if dist_sq > 1e-12 {
        if dist_sq >= ext * ext {
            return None;
        }
        let dist = dist_sq.sqrt();
        let normal = delta / dist;
        Some((closest, normal, ext - dist))
    } else {
        // Sphere center lies inside the box; push out along the shallowest face.
        let dx = h.x - local_s.x.abs();
        let dy = h.y - local_s.y.abs();
        let dz = h.z - local_s.z.abs();
        if dx <= dy && dx <= dz {
            let sign = if local_s.x >= 0.0 { 1.0 } else { -1.0 };
            let face_pt = Vec3::new(sign * h.x, local_s.y, local_s.z);
            Some((face_pt, Vec3::new(sign, 0.0, 0.0), dx + ext))
        } else if dy <= dz {
            let sign = if local_s.y >= 0.0 { 1.0 } else { -1.0 };
            let face_pt = Vec3::new(local_s.x, sign * h.y, local_s.z);
            Some((face_pt, Vec3::new(0.0, sign, 0.0), dy + ext))
        } else {
            let sign = if local_s.z >= 0.0 { 1.0 } else { -1.0 };
            let face_pt = Vec3::new(local_s.x, local_s.y, sign * h.z);
            Some((face_pt, Vec3::new(0.0, 0.0, sign), dz + ext))
        }
    }
}

/// Sphere A vs OBB B. Returned normal points from B toward A.
fn sphere_vs_box(
    pos_s: Vec3,
    ext: f32,
    pos_b: Vec3,
    rot_b: Quat,
    h: Vec3,
) -> Option<(Vec3, Vec3, f32)> {
    let local_s = rot_b.conjugate() * (pos_s - pos_b);
    let (local_pt, local_n, pen) = sphere_vs_local_aabb(local_s, ext, h)?;
    Some((pos_b + rot_b * local_pt, rot_b * local_n, pen))
}

/// Closest point on segment `[a, b]` to point `p`.
fn closest_point_on_segment(a: Vec3, b: Vec3, p: Vec3) -> Vec3 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq <= 1e-12 {
        return a;
    }
    let t = (p - a).dot(ab) / len_sq;
    a + ab * t.clamp(0.0, 1.0)
}

/// Closest points `(c1, c2)` between segments `[p1, q1]` and `[p2, q2]` (Ericson, RTCD).
fn closest_points_segment_segment(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> (Vec3, Vec3) {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.length_squared();
    let e = d2.length_squared();
    let f = d2.dot(r);

    let (s, t) = if a <= 1e-12 && e <= 1e-12 {
        (0.0, 0.0)
    } else if a <= 1e-12 {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= 1e-12 {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom.abs() > 1e-12 {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };

    (p1 + d1 * s, p2 + d2 * t)
}

/// Analytical closest parameter(s) along segment `[s0, s1]` to AABB `[-h, +h]`.
///
/// Exploits convexity of `dist_sq(s(t), AABB)` across the slab breakpoints `s(t)[i] == ±h[i]`.
#[allow(clippy::too_many_arguments)]
fn capsule_vs_box(
    idx_a: usize,
    idx_b: usize,
    flipped: bool,
    cap_pos: Vec3,
    cap_rot: Quat,
    half_height: f32,
    cap_extent: f32,
    box_pos: Vec3,
    box_rot: Quat,
    box_h: Vec3,
    out: &mut Vec<Contact>,
) {
    let up = cap_rot * Vec3::Y;
    let w0 = cap_pos - up * half_height;
    let w1 = cap_pos + up * half_height;
    let inv_box_rot = box_rot.conjugate();
    let s0 = inv_box_rot * (w0 - box_pos);
    let s1 = inv_box_rot * (w1 - box_pos);
    let d = s1 - s0;

    // Collect piecewise-quadratic breakpoints where s(t) crosses any box face plane.
    let mut breaks = [0.0_f32; 8];
    let mut n_breaks = 2_usize;
    breaks[0] = 0.0;
    breaks[1] = 1.0;
    for axis in 0..3 {
        if d[axis].abs() > 1e-8 {
            for bound in [-box_h[axis], box_h[axis]] {
                let t = (bound - s0[axis]) / d[axis];
                if t > 0.0 && t < 1.0 {
                    breaks[n_breaks] = t;
                    n_breaks += 1;
                }
            }
        }
    }
    let slice = &mut breaks[..n_breaks];
    slice.sort_by(f32::total_cmp);

    let dist_sq_at = |t: f32| -> f32 {
        let p = s0 + d * t;
        (p - p.clamp(-box_h, box_h)).length_squared()
    };

    let mut best_t = 0.0_f32;
    let mut best_dist_sq = dist_sq_at(0.0);
    let mut flat_range: Option<(f32, f32)> = None;

    for w in slice.windows(2) {
        let ta = w[0];
        let tb = w[1];
        if tb - ta <= 1e-7 {
            continue;
        }
        let tm = 0.5 * (ta + tb);
        let pm = s0 + d * tm;
        let mut qa = 0.0_f32;
        let mut qb = 0.0_f32;
        for axis in 0..3 {
            if pm[axis] > box_h[axis] {
                let off = s0[axis] - box_h[axis];
                qa += d[axis] * d[axis];
                qb += d[axis] * off;
            } else if pm[axis] < -box_h[axis] {
                let off = s0[axis] + box_h[axis];
                qa += d[axis] * d[axis];
                qb += d[axis] * off;
            }
        }
        let t_cand = if qa > 1e-10 {
            (-qb / qa).clamp(ta, tb)
        } else {
            tm
        };
        let dsq = dist_sq_at(t_cand);
        if dsq + 1e-6 < best_dist_sq {
            best_dist_sq = dsq;
            best_t = t_cand;
            flat_range = if qa <= 1e-10 { Some((ta, tb)) } else { None };
        } else if (dsq - best_dist_sq).abs() <= 1e-6 && qa <= 1e-10 {
            flat_range = Some(match flat_range {
                Some((lo, hi)) => (lo.min(ta), hi.max(tb)),
                None => (ta, tb),
            });
        }
    }

    let dsq_end = dist_sq_at(1.0);
    if dsq_end + 1e-6 < best_dist_sq {
        best_dist_sq = dsq_end;
        best_t = 1.0;
        flat_range = None;
    }

    if best_dist_sq >= cap_extent * cap_extent {
        return;
    }

    // Gather up to 2 contact sample parameters along the capsule segment for stable flat resting.
    let mut sample_ts = [0.0_f32; 2];
    let mut n_samples = 0_usize;
    if let Some((lo, hi)) = flat_range {
        if (hi - lo) * d.length() > 1e-3 {
            sample_ts[0] = lo;
            sample_ts[1] = hi;
            n_samples = 2;
        }
    }
    if n_samples == 0 {
        sample_ts[0] = best_t;
        n_samples = 1;
        // If an endpoint also penetrates cleanly and is well separated from best_t, include it.
        let other_end = if best_t < 0.5 { 1.0 } else { 0.0 };
        if (other_end - best_t).abs() * d.length() > 1e-3
            && dist_sq_at(other_end) < cap_extent * cap_extent
        {
            sample_ts[1] = other_end;
            n_samples = 2;
        }
    }

    for &t in &sample_ts[..n_samples] {
        let local_p = s0 + d * t;
        if let Some((local_pt, local_n, pen)) = sphere_vs_local_aabb(local_p, cap_extent, box_h) {
            let world_pt = box_pos + box_rot * local_pt;
            let world_n = box_rot * local_n; // points from box toward capsule
            out.push(Contact {
                body_a: idx_a,
                body_b: Some(idx_b),
                point: world_pt,
                normal: if flipped { -world_n } else { world_n },
                penetration: pen,
            });
        }
    }
}

/// Separating-axis theorem test + Sutherland-Hodgman face clipping for Box A vs Box B.
#[allow(clippy::too_many_arguments)]
fn box_vs_box(
    idx_a: usize,
    pos_a: Vec3,
    rot_a: Quat,
    ext_a: Vec3,
    idx_b: usize,
    pos_b: Vec3,
    rot_b: Quat,
    ext_b: Vec3,
    out: &mut Vec<Contact>,
) {
    let mat_a = Mat3::from_quat(rot_a);
    let mat_b = Mat3::from_quat(rot_b);
    let axes_a = [mat_a.x_axis, mat_a.y_axis, mat_a.z_axis];
    let axes_b = [mat_b.x_axis, mat_b.y_axis, mat_b.z_axis];
    let center_delta = pos_a - pos_b;

    let overlap_on = |axis: Vec3| -> f32 {
        let pa = ext_a.x * axis.dot(axes_a[0]).abs()
            + ext_a.y * axis.dot(axes_a[1]).abs()
            + ext_a.z * axis.dot(axes_a[2]).abs();
        let pb = ext_b.x * axis.dot(axes_b[0]).abs()
            + ext_b.y * axis.dot(axes_b[1]).abs()
            + ext_b.z * axis.dot(axes_b[2]).abs();
        pa + pb - center_delta.dot(axis).abs()
    };

    #[derive(Clone, Copy)]
    enum SatFeature {
        FaceA(usize),
        FaceB(usize),
        Edge(usize, usize),
    }

    let mut best_overlap = f32::INFINITY;
    let mut best_axis = Vec3::Y;
    let mut best_feature = SatFeature::FaceA(0);

    // 3 face normals of Box A.
    for (i, &axis) in axes_a.iter().enumerate() {
        let ov = overlap_on(axis);
        if ov <= 0.0 {
            return;
        }
        if ov < best_overlap {
            best_overlap = ov;
            best_axis = axis;
            best_feature = SatFeature::FaceA(i);
        }
    }

    // 3 face normals of Box B.
    for (j, &axis) in axes_b.iter().enumerate() {
        let ov = overlap_on(axis);
        if ov <= 0.0 {
            return;
        }
        if ov < best_overlap {
            best_overlap = ov;
            best_axis = axis;
            best_feature = SatFeature::FaceB(j);
        }
    }

    // 9 edge-edge cross axes (slight face preference avoids jitter on coplanar stacked boxes).
    let best_face_overlap = best_overlap;
    for (i, &ax_a) in axes_a.iter().enumerate() {
        for (j, &ax_b) in axes_b.iter().enumerate() {
            let cross = ax_a.cross(ax_b);
            let len_sq = cross.length_squared();
            if len_sq <= 1e-6 {
                continue;
            }
            let axis = cross / len_sq.sqrt();
            let ov = overlap_on(axis);
            if ov <= 0.0 {
                return;
            }
            if ov < best_face_overlap * 0.98 - 1e-4 && ov < best_overlap {
                best_overlap = ov;
                best_axis = axis;
                best_feature = SatFeature::Edge(i, j);
            }
        }
    }

    // Orient contact normal from B toward A.
    let normal = if best_axis.dot(center_delta) < 0.0 {
        -best_axis
    } else {
        best_axis
    };

    match best_feature {
        SatFeature::FaceA(axis_idx) => {
            emit_box_face_contacts(
                idx_a,
                idx_b,
                normal,
                best_overlap,
                pos_a,
                axes_a,
                ext_a,
                axis_idx,
                -normal,
                pos_b,
                axes_b,
                ext_b,
                out,
            );
        }
        SatFeature::FaceB(axis_idx) => {
            emit_box_face_contacts(
                idx_a,
                idx_b,
                normal,
                best_overlap,
                pos_b,
                axes_b,
                ext_b,
                axis_idx,
                normal,
                pos_a,
                axes_a,
                ext_a,
                out,
            );
        }
        SatFeature::Edge(i, j) => {
            // Find the supporting edges on A (in direction -normal) and B (in direction +normal).
            let mut pa = pos_a;
            for k in 0..3 {
                if k != i {
                    let sign = if axes_a[k].dot(-normal) >= 0.0 {
                        1.0
                    } else {
                        -1.0
                    };
                    pa += axes_a[k] * (sign * ext_a[k]);
                }
            }
            let mut pb = pos_b;
            for k in 0..3 {
                if k != j {
                    let sign = if axes_b[k].dot(normal) >= 0.0 {
                        1.0
                    } else {
                        -1.0
                    };
                    pb += axes_b[k] * (sign * ext_b[k]);
                }
            }
            let (ca, cb) = closest_points_segment_segment(
                pa - axes_a[i] * ext_a[i],
                pa + axes_a[i] * ext_a[i],
                pb - axes_b[j] * ext_b[j],
                pb + axes_b[j] * ext_b[j],
            );
            out.push(Contact {
                body_a: idx_a,
                body_b: Some(idx_b),
                point: 0.5 * (ca + cb),
                normal,
                penetration: best_overlap,
            });
        }
    }
}

/// Clips the incident box face against the four side planes of the reference box face,
/// emitting up to 4 well-spread contacts.
#[allow(clippy::too_many_arguments)]
fn emit_box_face_contacts(
    idx_a: usize,
    idx_b: usize,
    contact_normal: Vec3,
    fallback_pen: f32,
    ref_pos: Vec3,
    ref_axes: [Vec3; 3],
    ref_ext: Vec3,
    ref_axis_idx: usize,
    ref_normal: Vec3,
    inc_pos: Vec3,
    inc_axes: [Vec3; 3],
    inc_ext: Vec3,
    out: &mut Vec<Contact>,
) {
    // Pick the incident face whose outward normal is most anti-parallel to ref_normal.
    let mut inc_axis_idx = 0;
    let mut inc_sign = 1.0_f32;
    let mut min_dot = f32::INFINITY;
    for (k, &axis) in inc_axes.iter().enumerate() {
        let d = axis.dot(ref_normal);
        if d < min_dot {
            min_dot = d;
            inc_axis_idx = k;
            inc_sign = 1.0;
        }
        if -d < min_dot {
            min_dot = -d;
            inc_axis_idx = k;
            inc_sign = -1.0;
        }
    }

    let (iu, iv) = other_axes(inc_axis_idx);
    let inc_center = inc_pos + inc_axes[inc_axis_idx] * (inc_sign * inc_ext[inc_axis_idx]);
    let du = inc_axes[iu] * inc_ext[iu];
    let dv = inc_axes[iv] * inc_ext[iv];

    let mut poly = [Vec3::ZERO; 16];
    let mut poly_len = 4_usize;
    poly[0] = inc_center - du - dv;
    poly[1] = inc_center + du - dv;
    poly[2] = inc_center + du + dv;
    poly[3] = inc_center - du + dv;

    // Clip against the 4 side planes of the reference face.
    let (ru, rv) = other_axes(ref_axis_idx);
    let clip_planes = [
        (ref_axes[ru], ref_pos.dot(ref_axes[ru]) + ref_ext[ru]),
        (-ref_axes[ru], ref_pos.dot(-ref_axes[ru]) + ref_ext[ru]),
        (ref_axes[rv], ref_pos.dot(ref_axes[rv]) + ref_ext[rv]),
        (-ref_axes[rv], ref_pos.dot(-ref_axes[rv]) + ref_ext[rv]),
    ];

    let mut scratch = [Vec3::ZERO; 16];
    for (plane_n, plane_offset) in clip_planes {
        if poly_len == 0 {
            break;
        }
        poly_len =
            clip_polygon_against_plane(&poly[..poly_len], plane_n, plane_offset, &mut scratch);
        poly[..poly_len].copy_from_slice(&scratch[..poly_len]);
    }

    // Keep clipped vertices behind or on the reference face plane.
    let ref_plane_offset = ref_pos.dot(ref_normal) + ref_ext[ref_axis_idx];
    let mut kept = [(Vec3::ZERO, 0.0_f32); 16];
    let mut kept_len = 0_usize;
    for &v in &poly[..poly_len] {
        let pen = ref_plane_offset - v.dot(ref_normal);
        if pen > -1e-4 {
            kept[kept_len] = (v, pen.max(0.0));
            kept_len += 1;
        }
    }

    if kept_len == 0 {
        out.push(Contact {
            body_a: idx_a,
            body_b: Some(idx_b),
            point: inc_center,
            normal: contact_normal,
            penetration: fallback_pen,
        });
        return;
    }

    if kept_len <= 4 {
        for &(pt, pen) in &kept[..kept_len] {
            out.push(Contact {
                body_a: idx_a,
                body_b: Some(idx_b),
                point: pt,
                normal: contact_normal,
                penetration: pen,
            });
        }
        return;
    }

    // Reduce >4 clipped polygon vertices to 4 maximally spread contact points.
    let mut chosen = [0_usize; 4];
    let mut max_pen = -1.0_f32;
    for (i, &(_, pen)) in kept[..kept_len].iter().enumerate() {
        if pen > max_pen {
            max_pen = pen;
            chosen[0] = i;
        }
    }

    for slot in 1..4 {
        let mut best_idx = chosen[0];
        let mut best_min_dist = -1.0_f32;
        for (i, &(pt, _)) in kept[..kept_len].iter().enumerate() {
            let mut min_d = f32::INFINITY;
            for &c_idx in &chosen[..slot] {
                min_d = min_d.min((pt - kept[c_idx].0).length_squared());
            }
            if min_d > best_min_dist {
                best_min_dist = min_d;
                best_idx = i;
            }
        }
        chosen[slot] = best_idx;
    }

    for &idx in &chosen {
        let (pt, pen) = kept[idx];
        out.push(Contact {
            body_a: idx_a,
            body_b: Some(idx_b),
            point: pt,
            normal: contact_normal,
            penetration: pen,
        });
    }
}

#[inline]
fn other_axes(axis: usize) -> (usize, usize) {
    match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

/// Clips a convex polygon to the half-space `plane_n.dot(p) <= plane_offset`.
fn clip_polygon_against_plane(
    input: &[Vec3],
    plane_n: Vec3,
    plane_offset: f32,
    output: &mut [Vec3; 16],
) -> usize {
    const EPS: f32 = 1e-5;
    let n = input.len();
    if n == 0 {
        return 0;
    }
    let mut count = 0_usize;
    let mut prev = input[n - 1];
    let mut prev_dist = plane_n.dot(prev) - plane_offset;
    let mut prev_in = prev_dist <= EPS;

    for &curr in input {
        let curr_dist = plane_n.dot(curr) - plane_offset;
        let curr_in = curr_dist <= EPS;

        if curr_in {
            if !prev_in && count < 16 {
                let denom = prev_dist - curr_dist;
                let t = if denom.abs() > 1e-12 {
                    (prev_dist / denom).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                output[count] = prev.lerp(curr, t);
                count += 1;
            }
            if count < 16 {
                output[count] = curr;
                count += 1;
            }
        } else if prev_in && count < 16 {
            let denom = prev_dist - curr_dist;
            let t = if denom.abs() > 1e-12 {
                (prev_dist / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            output[count] = prev.lerp(curr, t);
            count += 1;
        }

        prev = curr;
        prev_dist = curr_dist;
        prev_in = curr_in;
    }

    count
}

// ---------------------------------------------------------------------------
// Exact raycast and swept sphere-cast intersection primitives
// ---------------------------------------------------------------------------

fn ray_vs_body(origin: Vec3, dir: Vec3, max_dist: f32, body: &RigidBody) -> Option<(f32, Vec3)> {
    match body.shape {
        ColliderShape::Sphere { extent } => {
            ray_vs_sphere(origin, dir, max_dist, body.position, extent.abs())
        }
        ColliderShape::Box { half_extents } => ray_vs_obb(
            origin,
            dir,
            max_dist,
            body.position,
            normalize_quat(body.rotation),
            half_extents.abs(),
        ),
        ColliderShape::Capsule {
            half_height,
            extent,
        } => ray_vs_capsule(
            origin,
            dir,
            max_dist,
            body.position,
            normalize_quat(body.rotation),
            half_height.abs(),
            extent.abs(),
        ),
    }
}

fn sphere_cast_vs_body(
    origin: Vec3,
    dir: Vec3,
    sweep_extent: f32,
    max_dist: f32,
    body: &RigidBody,
) -> Option<(f32, Vec3)> {
    match body.shape {
        ColliderShape::Sphere { extent } => ray_vs_sphere(
            origin,
            dir,
            max_dist,
            body.position,
            extent.abs() + sweep_extent,
        ),
        ColliderShape::Capsule {
            half_height,
            extent,
        } => ray_vs_capsule(
            origin,
            dir,
            max_dist,
            body.position,
            normalize_quat(body.rotation),
            half_height.abs(),
            extent.abs() + sweep_extent,
        ),
        ColliderShape::Box { half_extents } => ray_vs_rounded_obb(
            origin,
            dir,
            max_dist,
            body.position,
            normalize_quat(body.rotation),
            half_extents.abs(),
            sweep_extent,
        ),
    }
}

fn ray_vs_sphere(
    origin: Vec3,
    dir: Vec3,
    max_dist: f32,
    center: Vec3,
    extent: f32,
) -> Option<(f32, Vec3)> {
    let oc = origin - center;
    let b = oc.dot(dir);
    let c = oc.length_squared() - extent * extent;
    if c <= 0.0 {
        return Some((0.0, normalize_or(oc, -dir)));
    }
    if b > 0.0 {
        return None;
    }
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()).max(0.0);
    if t > max_dist {
        return None;
    }
    let hit = origin + dir * t;
    Some((t, normalize_or(hit - center, -dir)))
}

fn ray_vs_obb(
    origin: Vec3,
    dir: Vec3,
    max_dist: f32,
    center: Vec3,
    rot: Quat,
    h: Vec3,
) -> Option<(f32, Vec3)> {
    let inv_rot = rot.conjugate();
    let lo = inv_rot * (origin - center);
    let ld = inv_rot * dir;

    // Origin already inside the box.
    if lo.x.abs() <= h.x && lo.y.abs() <= h.y && lo.z.abs() <= h.z {
        let local_n = nearest_aabb_face_normal(lo, h);
        return Some((0.0, rot * local_n));
    }

    let mut tmin = 0.0_f32;
    let mut tmax = max_dist;
    let mut hit_axis: Option<(usize, f32)> = None;

    for axis in 0..3 {
        let d_comp = ld[axis];
        if d_comp.abs() < 1e-8 {
            if lo[axis] < -h[axis] || lo[axis] > h[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / d_comp;
            let (t0, t1, n_sign) = if inv >= 0.0 {
                (
                    (-h[axis] - lo[axis]) * inv,
                    (h[axis] - lo[axis]) * inv,
                    -1.0,
                )
            } else {
                ((h[axis] - lo[axis]) * inv, (-h[axis] - lo[axis]) * inv, 1.0)
            };
            if t0 > tmin {
                tmin = t0;
                hit_axis = Some((axis, n_sign));
            }
            tmax = tmax.min(t1);
            if tmin > tmax {
                return None;
            }
        }
    }

    if tmin > max_dist {
        return None;
    }
    let local_n = match hit_axis {
        Some((0, s)) => Vec3::new(s, 0.0, 0.0),
        Some((1, s)) => Vec3::new(0.0, s, 0.0),
        Some((_, s)) => Vec3::new(0.0, 0.0, s),
        None => -ld,
    };
    Some((tmin, rot * local_n))
}

fn nearest_aabb_face_normal(p: Vec3, h: Vec3) -> Vec3 {
    let dx = h.x - p.x.abs();
    let dy = h.y - p.y.abs();
    let dz = h.z - p.z.abs();
    if dx <= dy && dx <= dz {
        Vec3::new(if p.x >= 0.0 { 1.0 } else { -1.0 }, 0.0, 0.0)
    } else if dy <= dz {
        Vec3::new(0.0, if p.y >= 0.0 { 1.0 } else { -1.0 }, 0.0)
    } else {
        Vec3::new(0.0, 0.0, if p.z >= 0.0 { 1.0 } else { -1.0 })
    }
}

fn ray_vs_capsule(
    origin: Vec3,
    dir: Vec3,
    max_dist: f32,
    center: Vec3,
    rot: Quat,
    hh: f32,
    extent: f32,
) -> Option<(f32, Vec3)> {
    let inv_rot = rot.conjugate();
    let lo = inv_rot * (origin - center);
    let ld = inv_rot * dir;

    // Check if ray origin starts inside the capsule.
    let seg_closest = Vec3::new(0.0, lo.y.clamp(-hh, hh), 0.0);
    if (lo - seg_closest).length_squared() <= extent * extent {
        let local_n = normalize_or(lo - seg_closest, -ld);
        return Some((0.0, rot * local_n));
    }

    let mut best: Option<(f32, Vec3)> = None;
    let mut best_t = max_dist;

    // Cylinder side: x^2 + z^2 = extent^2, |y| <= hh.
    let a = ld.x * ld.x + ld.z * ld.z;
    let b = lo.x * ld.x + lo.z * ld.z;
    let c = lo.x * lo.x + lo.z * lo.z - extent * extent;
    if a > 1e-10 {
        let disc = b * b - a * c;
        if disc >= 0.0 {
            let t = (-b - disc.sqrt()) / a;
            if t >= 0.0 && t <= best_t {
                let p = lo + ld * t;
                if p.y.abs() <= hh {
                    best_t = t;
                    best = Some((t, normalize_or(Vec3::new(p.x, 0.0, p.z), -ld)));
                }
            }
        }
    }

    // End cap spheres at (0, ±hh, 0).
    for cap_y in [-hh, hh] {
        if let Some((t, n)) = ray_vs_sphere(lo, ld, best_t, Vec3::new(0.0, cap_y, 0.0), extent) {
            if t <= best_t {
                best_t = t;
                best = Some((t, n));
            }
        }
    }

    best.map(|(t, local_n)| (t, rot * local_n))
}

/// Exact ray intersection against the Minkowski sum `OBB([-h, +h]) ⊕ Sphere(fillet)`.
///
/// Decomposes the rounded box into 6 offset face rectangles, 12 edge cylinders, and 8 corner spheres.
fn ray_vs_rounded_obb(
    origin: Vec3,
    dir: Vec3,
    max_dist: f32,
    center: Vec3,
    rot: Quat,
    h: Vec3,
    fillet: f32,
) -> Option<(f32, Vec3)> {
    let inv_rot = rot.conjugate();
    let lo = inv_rot * (origin - center);
    let ld = inv_rot * dir;

    let clamped = lo.clamp(-h, h);
    let delta = lo - clamped;
    if delta.length_squared() <= fillet * fillet {
        let local_n = if delta.length_squared() > 1e-12 {
            delta.normalize()
        } else {
            nearest_aabb_face_normal(lo, h)
        };
        return Some((0.0, rot * local_n));
    }

    let mut best: Option<(f32, Vec3)> = None;
    let mut best_t = max_dist;

    // 1. Six offset face rectangles.
    for axis in 0..3 {
        let d_comp = ld[axis];
        if d_comp.abs() <= 1e-8 {
            continue;
        }
        let (u, v) = other_axes(axis);
        for sign in [-1.0_f32, 1.0] {
            // Only enter from outside the face.
            if d_comp * sign >= 0.0 {
                continue;
            }
            let plane = sign * (h[axis] + fillet);
            let t = (plane - lo[axis]) / d_comp;
            if t >= 0.0 && t <= best_t {
                let p = lo + ld * t;
                if p[u].abs() <= h[u] && p[v].abs() <= h[v] {
                    let mut n = Vec3::ZERO;
                    n[axis] = sign;
                    best_t = t;
                    best = Some((t, n));
                }
            }
        }
    }

    // 2. Twelve edge cylinders aligned with local X, Y, and Z.
    for axis in 0..3 {
        let (u, v) = other_axes(axis);
        let a = ld[u] * ld[u] + ld[v] * ld[v];
        if a <= 1e-10 {
            continue;
        }
        for su in [-1.0_f32, 1.0] {
            for sv in [-1.0_f32, 1.0] {
                let ou = lo[u] - su * h[u];
                let ov = lo[v] - sv * h[v];
                let b = ou * ld[u] + ov * ld[v];
                let c = ou * ou + ov * ov - fillet * fillet;
                let disc = b * b - a * c;
                if disc < 0.0 {
                    continue;
                }
                let t = (-b - disc.sqrt()) / a;
                if t >= 0.0 && t <= best_t {
                    let p = lo + ld * t;
                    if p[axis].abs() <= h[axis] {
                        let mut n = Vec3::ZERO;
                        n[u] = p[u] - su * h[u];
                        n[v] = p[v] - sv * h[v];
                        best_t = t;
                        best = Some((t, normalize_or(n, -ld)));
                    }
                }
            }
        }
    }

    // 3. Eight corner spheres.
    for sx in [-1.0_f32, 1.0] {
        for sy in [-1.0_f32, 1.0] {
            for sz in [-1.0_f32, 1.0] {
                let corner = Vec3::new(sx * h.x, sy * h.y, sz * h.z);
                if let Some((t, n)) = ray_vs_sphere(lo, ld, best_t, corner, fillet) {
                    if t <= best_t {
                        best_t = t;
                        best = Some((t, n));
                    }
                }
            }
        }
    }

    best.map(|(t, local_n)| (t, rot * local_n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cube;

    #[test]
    fn free_fall_kinematics_matches_analytic_trajectory() {
        let mut world = PhysicsWorld::new();
        world.floor_y = None;
        let y0 = 20.0_f32;
        let id = world.add_body(RigidBody::dynamic_sphere(Vec3::new(0.0, y0, 0.0), 0.5, 1.0));

        let dt = 1.0 / 60.0;
        let frames = 60;
        for _ in 0..frames {
            world.step(dt);
        }

        let t = frames as f32 * dt;
        let expected_y = y0 + 0.5 * world.gravity.y * t * t;
        let expected_vy = world.gravity.y * t;
        let body = world.body(id).unwrap();

        assert!(
            (body.position.y - expected_y).abs() < 0.05,
            "expected y ≈ {expected_y}, got {}",
            body.position.y
        );
        assert!(
            (body.linear_velocity.y - expected_vy).abs() < 0.02,
            "expected vy ≈ {expected_vy}, got {}",
            body.linear_velocity.y
        );
    }

    #[test]
    fn floor_bounce_rebounds_and_never_tunnels() {
        let mut world = PhysicsWorld::new();
        world.floor_y = Some(0.0);
        let extent = 0.5_f32;
        let mut sphere = RigidBody::dynamic_sphere(Vec3::new(0.0, 4.0, 0.0), extent, 1.0);
        sphere.restitution = 0.8;
        let id = world.add_body(sphere);

        let dt = 1.0 / 60.0;
        let mut hit_floor = false;
        let mut max_rebound_y = 0.0_f32;
        let mut min_y = f32::INFINITY;

        for _ in 0..180 {
            world.step(dt);
            let b = world.body(id).unwrap();
            min_y = min_y.min(b.position.y);
            if b.linear_velocity.y > 0.5 {
                hit_floor = true;
            }
            if hit_floor {
                max_rebound_y = max_rebound_y.max(b.position.y);
            }
        }

        assert!(
            hit_floor,
            "sphere should rebound upward after striking the floor"
        );
        assert!(
            min_y >= extent - 0.05,
            "sphere should never tunnel below floor_y (min_y = {min_y})"
        );
        // Elastic rebound with e = 0.8 should reach roughly e^2 * drop_height ≈ 0.64 * 3.5 + 0.5 ≈ 2.74.
        assert!(
            max_rebound_y > 2.0,
            "expected substantial rebound height (> 2.0), got {max_rebound_y}"
        );
    }

    #[test]
    fn stacked_dynamic_boxes_settle_stably_over_two_seconds() {
        let mut world = PhysicsWorld::new();
        world.floor_y = Some(0.0);
        let half = Vec3::splat(0.5);

        let mut b_bottom = RigidBody::dynamic_box(Vec3::new(0.0, 0.51, 0.0), half, 2.0);
        b_bottom.restitution = 0.0;
        b_bottom.friction = 0.6;
        let id_bottom = world.add_body(b_bottom);

        let mut b_top = RigidBody::dynamic_box(Vec3::new(0.0, 1.53, 0.0), half, 1.0);
        b_top.restitution = 0.0;
        b_top.friction = 0.6;
        let id_top = world.add_body(b_top);

        let dt = 1.0 / 60.0;
        for _ in 0..120 {
            world.step(dt);
        }

        let bottom = world.body(id_bottom).unwrap();
        let top = world.body(id_top).unwrap();

        assert!(
            (bottom.position.y - 0.5).abs() < 0.05,
            "bottom box should rest near y=0.5, got {}",
            bottom.position.y
        );
        assert!(
            (top.position.y - 1.5).abs() < 0.06,
            "top box should rest near y=1.5, got {}",
            top.position.y
        );
        assert!(
            bottom.position.x.abs() < 0.05 && bottom.position.z.abs() < 0.05,
            "bottom box drifted horizontally: {:?}",
            bottom.position
        );
        assert!(
            top.position.x.abs() < 0.05 && top.position.z.abs() < 0.05,
            "top box drifted horizontally: {:?}",
            top.position
        );
        assert!(
            bottom.linear_velocity.length() < 0.1 && top.linear_velocity.length() < 0.1,
            "stacked boxes should settle: v_bottom={:?}, v_top={:?}",
            bottom.linear_velocity,
            top.linear_velocity
        );
    }

    #[test]
    fn elastic_sphere_sphere_head_on_conserves_momentum_and_exchanges_velocities() {
        let mut world = PhysicsWorld::new();
        world.gravity = Vec3::ZERO;
        world.floor_y = None;

        let mut s_a = RigidBody::dynamic_sphere(Vec3::new(-1.5, 0.0, 0.0), 0.5, 2.0);
        s_a.linear_velocity = Vec3::new(4.0, 0.0, 0.0);
        s_a.restitution = 1.0;
        s_a.friction = 0.0;
        let id_a = world.add_body(s_a);

        let mut s_b = RigidBody::dynamic_sphere(Vec3::new(1.5, 0.0, 0.0), 0.5, 2.0);
        s_b.linear_velocity = Vec3::ZERO;
        s_b.restitution = 1.0;
        s_b.friction = 0.0;
        let id_b = world.add_body(s_b);

        let initial_momentum = s_a.mass * s_a.linear_velocity + s_b.mass * s_b.linear_velocity;

        let dt = 1.0 / 60.0;
        for _ in 0..60 {
            world.step(dt);
        }

        let a = world.body(id_a).unwrap();
        let b = world.body(id_b).unwrap();
        let final_momentum = a.mass * a.linear_velocity + b.mass * b.linear_velocity;

        assert!(
            (final_momentum - initial_momentum).length() < 1e-3,
            "momentum not conserved: initial={initial_momentum:?}, final={final_momentum:?}"
        );
        assert!(
            a.linear_velocity.x.abs() < 0.05,
            "first sphere should stop after equal-mass elastic impact, got {:?}",
            a.linear_velocity
        );
        assert!(
            (b.linear_velocity.x - 4.0).abs() < 0.05,
            "second sphere should acquire v_x ≈ 4.0, got {:?}",
            b.linear_velocity
        );
    }

    #[test]
    fn capsule_vs_static_box_resolves_without_penetration() {
        let mut world = PhysicsWorld::new();
        world.floor_y = None;

        // Static platform box whose top surface is at y = 0.5.
        let platform = RigidBody::static_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(3.0, 0.5, 3.0));
        world.add_body(platform);

        // Capsule with half_height = 0.5 and extent = 0.25 -> total bottom offset is 0.75.
        let mut cap = RigidBody::dynamic_capsule(Vec3::new(0.0, 2.0, 0.0), 0.5, 0.25, 1.0);
        cap.restitution = 0.0;
        cap.friction = 0.5;
        let id_cap = world.add_body(cap);

        let dt = 1.0 / 60.0;
        for _ in 0..120 {
            world.step(dt);
        }

        let c = world.body(id_cap).unwrap();
        let expected_y = 0.5 + 0.5 + 0.25; // box top (0.5) + half_height (0.5) + extent (0.25) = 1.25
        assert!(
            (c.position.y - expected_y).abs() < 0.04,
            "capsule should rest on top of static box at y ≈ {expected_y}, got {}",
            c.position.y
        );
        assert!(
            c.position.y >= expected_y - 0.02,
            "capsule penetrated static box: y = {}",
            c.position.y
        );
    }

    #[test]
    fn bvh_raycast_sphere_cast_and_query_aabb_find_nearest_hits_and_ignore_misses() {
        let mut world = PhysicsWorld::new();
        let near_sphere = world.add_body(RigidBody::static_sphere(Vec3::new(0.0, 0.0, -5.0), 0.5));
        let far_box = world.add_body(RigidBody::static_box(
            Vec3::new(0.0, 0.0, -10.0),
            Vec3::splat(1.0),
        ));
        let side_cap = world.add_body(RigidBody::dynamic_capsule(
            Vec3::new(5.0, 0.0, -5.0),
            0.5,
            0.4,
            1.0,
        ));

        // Raycast along -Z should hit near_sphere first at distance 4.5.
        let hit = world
            .raycast(Vec3::ZERO, Vec3::NEG_Z, 20.0)
            .expect("ray should hit near sphere");
        assert_eq!(hit.body, near_sphere);
        assert!((hit.distance - 4.5).abs() < 1e-4, "dist = {}", hit.distance);
        assert!((hit.normal - Vec3::Z).length() < 1e-4);

        // Raycast starting beyond near_sphere should hit far_box at z = -9.0 (distance 3.0 from z = -6.0).
        let hit_box = world
            .raycast(Vec3::new(0.0, 0.0, -6.0), Vec3::NEG_Z, 20.0)
            .expect("ray should hit far box");
        assert_eq!(hit_box.body, far_box);
        assert!((hit_box.distance - 3.0).abs() < 1e-4);
        assert!((hit_box.normal - Vec3::Z).length() < 1e-4);

        // Raycast aimed at the side capsule should hit side_cap.
        let hit_cap = world
            .raycast(Vec3::new(5.0, 0.2, 0.0), Vec3::NEG_Z, 20.0)
            .expect("ray should hit capsule");
        assert_eq!(hit_cap.body, side_cap);
        assert!((hit_cap.distance - 4.6).abs() < 1e-4);

        // Raycast pointing away should miss everything.
        assert!(world.raycast(Vec3::ZERO, Vec3::Z, 20.0).is_none());

        // Raycast offset in X by 0.7 misses near_sphere (extent 0.5) and hits far_box (half_extent 1.0) instead.
        let miss_near_hit_far = world
            .raycast(Vec3::new(0.7, 0.0, 0.0), Vec3::NEG_Z, 20.0)
            .expect("ray at x=0.7 should pass near_sphere and hit far_box");
        assert_eq!(miss_near_hit_far.body, far_box);
        assert!(world
            .raycast(Vec3::new(0.7, 0.0, 0.0), Vec3::NEG_Z, 7.0)
            .is_none());

        // Swept sphere_cast offset in X by 0.7 with sweep extent 0.5 clips near_sphere within distance 7.0.
        let sweep = world
            .sphere_cast(Vec3::new(0.7, 0.0, 0.0), Vec3::NEG_Z, 0.5, 7.0)
            .expect("swept sphere should clip near sphere");
        assert_eq!(sweep.body, near_sphere);
        // Combined extent = 1.0, lateral offset = 0.7 -> axial offset = sqrt(1.0 - 0.49) ≈ 0.71414.
        let expected_sweep_dist = 5.0 - (1.0_f32 - 0.49_f32).sqrt();
        assert!(
            (sweep.distance - expected_sweep_dist).abs() < 1e-3,
            "expected sweep dist ≈ {expected_sweep_dist}, got {}",
            sweep.distance
        );

        // Swept sphere_cast against far_box directly along -Z from z = -6.0 with sweep extent 0.25.
        let box_sweep = world
            .sphere_cast(Vec3::new(0.0, 0.0, -6.0), Vec3::NEG_Z, 0.25, 10.0)
            .expect("swept sphere should hit far box");
        assert_eq!(box_sweep.body, far_box);
        assert!((box_sweep.distance - 2.75).abs() < 1e-4);
        assert!((box_sweep.point.z - (-9.0)).abs() < 1e-4);

        // query_aabb around near_sphere returns only near_sphere.
        let found = world.query_aabb(PhysicsAabb::new(
            Vec3::new(-1.0, -1.0, -6.0),
            Vec3::new(1.0, 1.0, -4.0),
        ));
        assert_eq!(found, vec![near_sphere]);

        // query_aabb in empty space returns nothing.
        assert!(world
            .query_aabb(PhysicsAabb::new(
                Vec3::new(100.0, 100.0, 100.0),
                Vec3::new(102.0, 102.0, 102.0),
            ))
            .is_empty());
    }

    #[test]
    fn sync_to_scene_updates_cube_transforms() {
        let mut world = PhysicsWorld::new();
        let mut b = RigidBody::dynamic_box(Vec3::new(1.5, 2.5, -3.5), Vec3::splat(0.5), 1.0);
        b.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
        let id = world.add_body(b);

        let mut scene = Scene3d::default();
        scene.cubes.push(Cube::default());
        scene.cubes.push(Cube::default());

        world.sync_to_scene(&mut scene, &[(id, 1)]);

        assert_eq!(scene.cubes[0].position, Vec3::ZERO);
        assert_eq!(scene.cubes[1].position, Vec3::new(1.5, 2.5, -3.5));
        assert!((scene.cubes[1].rotation.dot(b.rotation)).abs() > 0.9999);
    }

    #[test]
    fn off_center_impulse_and_torque_rotate_dynamic_body() {
        let mut world = PhysicsWorld::new();
        world.gravity = Vec3::ZERO;
        world.floor_y = None;

        let id = world.add_body(RigidBody::dynamic_box(Vec3::ZERO, Vec3::splat(0.5), 1.0));
        // Apply impulse at +X corner along +Z to generate -Y angular velocity.
        world.apply_impulse_at(id, Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.5, 0.0, 0.0));
        let before_rot = world.body(id).unwrap().rotation;
        assert!(world.body(id).unwrap().angular_velocity.y < -0.5);

        world.step(0.1);
        let after = world.body(id).unwrap();
        assert!((after.rotation.length() - 1.0).abs() < 1e-5);
        assert!(after.rotation.angle_between(before_rot) > 0.1);
        assert!(after.position.z > 0.1);
    }

    #[test]
    fn capsule_capsule_and_sphere_box_contacts_separate_cleanly() {
        let mut world = PhysicsWorld::new();
        world.gravity = Vec3::ZERO;
        world.floor_y = None;

        let mut cap_a = RigidBody::dynamic_capsule(Vec3::new(-0.3, 0.0, 0.0), 0.5, 0.3, 1.0);
        cap_a.linear_velocity = Vec3::new(2.0, 0.0, 0.0);
        cap_a.restitution = 0.5;
        let id_ca = world.add_body(cap_a);

        let mut cap_b = RigidBody::dynamic_capsule(Vec3::new(0.3, 0.0, 0.0), 0.5, 0.3, 1.0);
        cap_b.linear_velocity = Vec3::new(-2.0, 0.0, 0.0);
        cap_b.restitution = 0.5;
        let id_cb = world.add_body(cap_b);

        for _ in 0..20 {
            world.step(1.0 / 60.0);
        }

        let ca = world.body(id_ca).unwrap();
        let cb = world.body(id_cb).unwrap();
        assert!(
            (cb.position.x - ca.position.x) > 0.6,
            "capsules should separate cleanly after collision: a={}, b={}",
            ca.position.x,
            cb.position.x
        );

        // Sphere resting on rotated static box does not fall through.
        let mut world2 = PhysicsWorld::new();
        world2.floor_y = None;
        world2.add_body(RigidBody::static_box(Vec3::ZERO, Vec3::new(2.0, 0.5, 2.0)));
        let id_s = world2.add_body(RigidBody::dynamic_sphere(
            Vec3::new(0.0, 1.5, 0.0),
            0.4,
            1.0,
        ));
        for _ in 0..90 {
            world2.step(1.0 / 60.0);
        }
        let s = world2.body(id_s).unwrap();
        assert!(
            (s.position.y - 0.9).abs() < 0.05,
            "sphere should rest on box top at y ≈ 0.9, got {}",
            s.position.y
        );
    }

    #[test]
    fn bvh_matches_brute_force_over_many_bodies() {
        let mut world = PhysicsWorld::new();
        let mut entries = Vec::new();
        for i in 0..40 {
            let x = (i % 8) as f32 * 2.0;
            let z = (i / 8) as f32 * 2.0;
            let id = world.add_body(RigidBody::static_sphere(Vec3::new(x, 0.0, z), 0.4));
            entries.push((id, world.body(id).unwrap().world_aabb()));
        }
        let bvh = PhysicsBvh::build(&entries);
        let query = PhysicsAabb::new(Vec3::new(1.5, -1.0, 1.5), Vec3::new(6.5, 1.0, 4.5));

        let mut bvh_hits = Vec::new();
        bvh.query_aabb(query, &mut bvh_hits);
        bvh_hits.sort();

        let mut brute_hits: Vec<BodyId> = entries
            .iter()
            .filter(|(_, aabb)| aabb.intersects(query))
            .map(|(id, _)| *id)
            .collect();
        brute_hits.sort();

        assert_eq!(bvh_hits, brute_hits);
        assert!(!bvh_hits.is_empty());
        assert_eq!(world.body_count(), 40);
    }
}
