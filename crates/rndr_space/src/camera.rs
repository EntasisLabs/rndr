//! A perspective camera that orbits a target, and the projection it makes in
//! one slot.

use crate::curve::{add, dot, finite, mix, mix3, scale, sub, V3};

/// Nearest depth that still projects. Closer than this, or behind the
/// camera, a point has no place on screen.
pub const NEAR: f32 = 0.06;

/// The slot height, in points, at which sizes given in points are exact.
const REFERENCE: f32 = 940.0;

/// Looks at [`target`](Self::target) from [`distance`](Self::distance) away.
///
/// The world is right-handed for a screen: +x right, +y **down**, as in the
/// rest of rndr, and +z toward the viewer. Angles are radians.
///
/// Two cameras are a journey: [`Camera::between`] goes from one to the other
/// and back along the same path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// What it looks at.
    pub target: [f32; 3],
    /// How far back it sits. Always above zero.
    pub distance: f32,
    /// Turn about the vertical axis; positive moves the camera right.
    pub yaw: f32,
    /// Tilt; positive raises the camera to look down.
    pub pitch: f32,
    /// Focal length, as a share of the slot's fitted height (its height, or
    /// two thirds of its width when that is less).
    pub focal: f32,
    /// Where the target shows, as a share of the slot from its top left.
    pub center: [f32; 2],
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            target: [0.0; 3],
            distance: 3.0,
            yaw: 0.0,
            pitch: 0.0,
            focal: 1.0,
            center: [0.5, 0.5],
        }
    }
}

impl Camera {
    /// Looks straight at `target` from `distance` in front of it.
    pub fn new(target: [f32; 3], distance: f32) -> Self {
        Self {
            target,
            distance,
            ..Self::default()
        }
    }

    /// Far enough back to show a sphere of `radius` around `center` with a
    /// margin, such as [`crate::Scene::bounds`].
    pub fn framing(center: [f32; 3], radius: f32) -> Self {
        let camera = Self::default();
        Self {
            target: center,
            distance: radius.max(0.05) * (1.0 + camera.focal / 0.40),
            ..camera
        }
    }

    /// Turned by `yaw` and `pitch`.
    pub fn turned(mut self, yaw: f32, pitch: f32) -> Self {
        self.yaw += yaw;
        self.pitch += pitch;
        self
    }

    /// The same view, looking at `target` from `distance`.
    pub fn close_to(mut self, target: [f32; 3], distance: f32) -> Self {
        self.target = target;
        self.distance = distance;
        self
    }

    /// The camera `u` (0 to 1) of the way from `a` to `b`. Distance changes
    /// evenly on a log scale, so passing close to something takes as long as
    /// backing far away from it. Exact at both ends.
    pub fn between(a: &Self, b: &Self, u: f32) -> Self {
        if u <= 0.0 {
            return *a;
        }
        if u >= 1.0 {
            return *b;
        }
        Self {
            target: mix3(a.target, b.target, u),
            distance: a.distance * (b.distance / a.distance).powf(u),
            yaw: mix(a.yaw, b.yaw, u),
            pitch: mix(a.pitch, b.pitch, u),
            focal: mix(a.focal, b.focal, u),
            center: [
                mix(a.center[0], b.center[0], u),
                mix(a.center[1], b.center[1], u),
            ],
        }
    }

    /// Where the camera is.
    pub fn eye(&self) -> [f32; 3] {
        sub(self.target, scale(self.forward(), self.distance))
    }

    fn forward(&self) -> V3 {
        let ((sy, cy), (sp, cp)) = (self.yaw.sin_cos(), self.pitch.sin_cos());
        [-sy * cp, sp, -cy * cp]
    }

    /// This camera in a slot of `size` logical points.
    pub fn projection(&self, size: [f32; 2]) -> Projection {
        let ((sy, cy), (sp, cp)) = (self.yaw.sin_cos(), self.pitch.sin_cos());
        let fitted = size[1].min(size[0] / 1.5);
        Projection {
            size,
            eye: self.eye(),
            right: [cy, 0.0, -sy],
            down: [sy * sp, cp, cy * sp],
            forward: self.forward(),
            focal: self.focal * fitted,
            middle: [size[0] * self.center[0], size[1] * self.center[1]],
            distance: self.distance,
            scale: (fitted / REFERENCE).clamp(0.66, 1.5),
        }
    }
}

/// Where a world point shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projected {
    /// Logical points from the slot's top left. May be outside the slot.
    pub at: [f32; 2],
    /// Distance in front of the camera, along its line of sight.
    pub depth: f32,
}

/// A [`Camera`] in a slot of one size, ready to project.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projection {
    pub(crate) size: [f32; 2],
    pub(crate) eye: V3,
    pub(crate) right: V3,
    pub(crate) down: V3,
    pub(crate) forward: V3,
    pub(crate) focal: f32,
    pub(crate) middle: [f32; 2],
    pub(crate) distance: f32,
    pub(crate) scale: f32,
}

impl Projection {
    /// Where `world` shows, or `None` nearer than [`NEAR`], behind the
    /// camera, or not finite.
    pub fn project(&self, world: [f32; 3]) -> Option<Projected> {
        let d = sub(world, self.eye);
        let depth = dot(d, self.forward);
        // Written so that a NaN depth is refused too.
        if !(depth.is_finite() && depth > NEAR) {
            return None;
        }
        let k = self.focal / depth;
        let at = [
            self.middle[0] + dot(d, self.right) * k,
            self.middle[1] + dot(d, self.down) * k,
        ];
        finite(&at).then_some(Projected { at, depth })
    }

    /// The world point `depth` in front of the camera that shows at `at`.
    pub fn unproject(&self, at: [f32; 2], depth: f32) -> [f32; 3] {
        let k = depth / self.focal;
        let across = scale(self.right, (at[0] - self.middle[0]) * k);
        let along = scale(self.down, (at[1] - self.middle[1]) * k);
        add(
            self.eye,
            add(scale(self.forward, depth), add(across, along)),
        )
    }

    /// Whether `at` is inside the slot.
    pub fn contains(&self, at: [f32; 2]) -> bool {
        (0.0..=self.size[0]).contains(&at[0]) && (0.0..=self.size[1]).contains(&at[1])
    }
}
