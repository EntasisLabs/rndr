//! Handles that move, turn and scale an object under the pointer.

use glam::{Quat, Vec3};

use crate::document::{degrees_near, quat, Placed};
use crate::scene::{OrbitCamera, Shape};

/// How near the pointer has to be to a handle, in points.
const REACH: f32 = 9.0;
/// Handle length as a share of the viewport's height.
const LENGTH: f32 = 0.16;
/// The same for the middle, which wins over the others there.
const MIDDLE: f32 = 7.0;
/// Points the pointer goes for something to get as large again from its middle.
const GROWS: f32 = 90.0;
/// Points along a drawn ring.
const RING: usize = 48;

/// What the handles change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Arrows along the axes of what the object is attached to, or else the
    /// world's.
    #[default]
    Move,
    /// Rings about the same axes as the arrows.
    Rotate,
    /// Handles along the object's own axes.
    Scale,
}

/// A camera and the viewport it fills, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Where it looks from.
    pub camera: OrbitCamera,
    /// Width and height.
    pub size: [f32; 2],
}

impl View {
    /// Width over height.
    pub fn aspect(&self) -> f32 {
        self.size[0] / self.size[1].max(1.0)
    }

    /// Where `at` shows. `None` behind the camera.
    pub fn project(&self, at: Vec3) -> Option<[f32; 2]> {
        let clip = self.camera.view_projection(self.aspect()) * at.extend(1.0);
        (clip.w > 1e-4).then(|| {
            [
                (clip.x / clip.w * 0.5 + 0.5) * self.size[0],
                (0.5 - clip.y / clip.w * 0.5) * self.size[1],
            ]
        })
    }

    /// `point` as a share of the viewport, for [`Scene3d::pick`](crate::Scene3d::pick).
    pub fn share(&self, point: [f32; 2]) -> [f32; 2] {
        [
            point[0] / self.size[0].max(1.0),
            point[1] / self.size[1].max(1.0),
        ]
    }

    /// The place `distance` away under `point`, as
    /// [`Hit::distance`](crate::Hit::distance) has it.
    pub fn place(&self, point: [f32; 2], distance: f32) -> Vec3 {
        let (eye, ray) = self.ray(point);
        eye + ray * distance
    }

    /// The place under `point` that is as deep in the picture as `beside`.
    pub fn place_beside(&self, point: [f32; 2], beside: Vec3) -> Vec3 {
        let (eye, ray) = self.ray(point);
        let forward = (self.camera.target - eye).normalize_or_zero();
        let depth = (beside - eye).dot(forward);
        // Every ray in a picture goes forward.
        eye + ray * (depth / ray.dot(forward).max(1e-3))
    }

    fn ray(&self, point: [f32; 2]) -> (Vec3, Vec3) {
        self.camera.ray(self.share(point), self.aspect())
    }
}

/// The handles on one object, as seen in one view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gizmo {
    tool: Tool,
    view: View,
    centre: Vec3,
    axes: [Vec3; 3],
    /// Whether there is nothing to scale along Y.
    flat: bool,
    /// How long the handles are in the world, so they look one size on screen.
    length: f32,
}

impl Gizmo {
    /// The handle in the middle. See [`Self::at`].
    pub const MIDDLE: usize = 3;

    /// Handles for `tool` at the joint of an object.
    pub fn new(tool: Tool, placed: &Placed, view: View) -> Self {
        let Placed { cube, joint, base } = placed;
        let camera = view.camera;
        let forward = (camera.target - camera.eye()).normalize_or_zero();
        let depth = (*joint - camera.eye()).dot(forward).max(0.1);
        let turn = match tool {
            Tool::Scale => cube.rotation,
            Tool::Move | Tool::Rotate => *base,
        };
        Self {
            tool,
            view,
            centre: *joint,
            axes: Vec3::AXES.map(|axis| turn * axis),
            flat: cube.shape == Shape::Plane,
            length: depth * camera.half_height(view.aspect()) * 2.0 * LENGTH,
        }
    }

    /// Each handle as a line to draw, in viewport points: X, Y, then Z. A
    /// handle that points at the viewer can't be dragged and is empty, and so
    /// is one that would scale a plane's missing thickness. A straight handle ends at its last point.
    pub fn lines(&self) -> [Vec<[f32; 2]>; 3] {
        [0, 1, 2].map(|axis| {
            let points = self.points(axis);
            let shown: Vec<_> = points
                .iter()
                .filter_map(|p| self.view.project(*p))
                .collect();
            if shown.len() == points.len() {
                shown
            } else {
                Vec::new()
            }
        })
    }

    /// The handle under `point`: 0 for X, 1 for Y, 2 for Z, and [`Self::MIDDLE`]
    /// where they meet. The middle moves over the ground, or scales every way alike.
    pub fn at(&self, point: [f32; 2]) -> Option<usize> {
        let middle = self.view.project(self.centre);
        let near = middle.is_some_and(|middle| length(middle, point) <= MIDDLE);
        if near && self.tool != Tool::Rotate {
            return Some(Self::MIDDLE);
        }
        let lines = self.lines();
        (0..3)
            .filter_map(|axis| {
                let near = lines[axis]
                    .windows(2)
                    .map(|l| distance(point, l[0], l[1]))
                    .min_by(f32::total_cmp)?;
                (near <= REACH).then_some((axis, near))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(axis, _)| axis)
    }

    /// Take hold of the handle under `point`. `value` is the property the tool
    /// changes, as the document has it.
    pub fn grab(&self, point: [f32; 2], value: Vec3) -> Option<Grab> {
        let axis = self.at(point)?;
        let start = match self.tool {
            _ if axis == Self::MIDDLE => 0.0,
            Tool::Move | Tool::Scale => self.along(axis, point)?,
            Tool::Rotate => 0.0,
        };
        // How the pointer moves for each radian, where the ring was grabbed.
        let mut turning = [0.0; 2];
        if self.tool == Tool::Rotate {
            let points = self.points(axis);
            let at = points.into_iter().min_by(|a, b| {
                let far = |p: &Vec3| self.view.project(*p).map_or(f32::MAX, |p| length(p, point));
                far(a).total_cmp(&far(b))
            })?;
            let tangent = self.axes[axis].cross(at - self.centre);
            let step = 0.01;
            let from = self.view.project(at - tangent * step)?;
            let to = self.view.project(at + tangent * step)?;
            turning = [0, 1].map(|i| (to[i] - from[i]) / (2.0 * step));
        }
        Some(Grab {
            gizmo: *self,
            axis,
            value,
            point,
            start,
            turning,
        })
    }

    /// The handle in the world. Rings show the half nearer the viewer.
    fn points(&self, axis: usize) -> Vec<Vec3> {
        let along = self.axes[axis];
        let toward = (self.view.camera.eye() - self.centre).normalize_or_zero();
        let facing = along.dot(toward).abs();
        if self.tool == Tool::Scale && self.flat && axis == 1 {
            return Vec::new();
        }
        if self.tool != Tool::Rotate {
            if facing > 0.97 {
                return Vec::new();
            }
            return vec![self.centre, self.centre + along * self.length];
        }
        let near = toward - along * along.dot(toward);
        let (near, turn) = if facing > 0.97 {
            (along.any_orthonormal_vector(), std::f32::consts::TAU)
        } else {
            (near.normalize(), std::f32::consts::PI)
        };
        let side = along.cross(near);
        (0..=RING)
            .map(|i| {
                let (sin, cos) = (i as f32 / RING as f32 * turn).sin_cos();
                self.centre + (side * cos + near * sin) * self.length
            })
            .collect()
    }

    /// How far the pointer went over the ground from `from` to `to`, along the axes
    /// that numbers count along.
    fn over_ground(&self, from: [f32; 2], to: [f32; 2]) -> Option<Vec3> {
        let [from, to] = [from, to].map(|point| {
            let (eye, ray) = self.view.ray(point);
            let far = (self.centre.y - eye.y) / ray.y;
            // Near the horizon it would be gone at once.
            let near = self.view.camera.distance * 20.0;
            (far > 0.0 && far < near).then(|| eye + ray * far)
        });
        let moved = (to? - from?).with_y(0.0);
        Some(Vec3::from(self.axes.map(|axis| axis.dot(moved))))
    }

    /// How far along an axis the pointer is, in the world.
    fn along(&self, axis: usize, point: [f32; 2]) -> Option<f32> {
        let along = self.axes[axis];
        let (eye, ray) = self.view.ray(point);
        let between = along.dot(ray);
        let spread = 1.0 - between * between;
        if spread < 1e-3 {
            return None;
        }
        let to = eye - self.centre;
        Some((to.dot(along) - to.dot(ray) * between) / spread)
    }
}

/// A handle being dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grab {
    gizmo: Gizmo,
    axis: usize,
    value: Vec3,
    point: [f32; 2],
    start: f32,
    turning: [f32; 2],
}

impl Grab {
    /// The handle: 0 for X, 1 for Y, 2 for Z, or [`Gizmo::MIDDLE`].
    pub fn axis(&self) -> usize {
        self.axis
    }

    /// The property's value with the pointer at `point`. It depends only on
    /// where the pointer is now, not on how it got there.
    pub fn drag(&self, point: [f32; 2]) -> Vec3 {
        self.drag_by(point, None)
    }

    /// [`Self::drag`] to whole multiples of `step`, which is in degrees when it
    /// turns. A turn that is about more than one axis goes in steps of that from
    /// where it was.
    pub fn drag_by(&self, point: [f32; 2], step: Option<f32>) -> Vec3 {
        let step = step.filter(|step| *step > 0.0);
        let whole = |v: f32| step.map_or(v, |step| (v / step).round() * step);
        let size = |v: f32| step.map_or(v, |step| whole(v).max(step));
        let mut value = self.value;
        match self.gizmo.tool {
            Tool::Move if self.axis == Gizmo::MIDDLE => {
                if let Some(moved) = self.gizmo.over_ground(self.point, point) {
                    for axis in 0..3 {
                        if moved[axis].abs() > 1e-4 {
                            value[axis] = whole(value[axis] + moved[axis]);
                        }
                    }
                }
            }
            Tool::Scale if self.axis == Gizmo::MIDDLE => {
                let [x, y] = [0, 1].map(|i| point[i] - self.point[i]);
                let grown = ((x - y) / GROWS).exp2();
                value *= size(value.x * grown).max(0.01) / value.x;
            }
            Tool::Move => {
                if let Some(now) = self.gizmo.along(self.axis, point) {
                    value[self.axis] = whole(value[self.axis] + now - self.start);
                }
            }
            Tool::Scale => {
                if let Some(now) = self.gizmo.along(self.axis, point) {
                    // Grabbing right at the centre would scale without end.
                    let start = self.start.max(self.gizmo.length * 0.2);
                    let grown = 1.0 + (now - self.start) / start;
                    value[self.axis] = size(value[self.axis] * grown).max(0.01);
                }
            }
            Tool::Rotate => {
                let [x, y] = self.turning;
                let moved = [point[0] - self.point[0], point[1] - self.point[1]];
                let angle = (moved[0] * x + moved[1] * y) / (x * x + y * y).max(1.0);
                let to = whole(value[self.axis] + angle.to_degrees());
                let by = (to - value[self.axis]).to_radians();
                value = match step {
                    None => turned(value, self.axis, angle),
                    Some(_) if is_plain(value, self.axis, by) => turned(value, self.axis, by),
                    Some(_) => turned(value, self.axis, whole(angle.to_degrees()).to_radians()),
                };
            }
        }
        value
    }
}

/// Whether a turn by `angle` radians about one of the axes that `degrees` count
/// along only changes that one number.
fn is_plain(degrees: Vec3, axis: usize, angle: f32) -> bool {
    let after = Quat::from_axis_angle(Vec3::AXES[axis], angle) * quat(degrees);
    let mut added = degrees;
    added[axis] += angle.to_degrees();
    quat(added).dot(after).abs() > 1.0 - 1e-6
}

/// Degrees after turning by `angle` radians about one of the axes they count
/// along.
fn turned(degrees: Vec3, axis: usize, angle: f32) -> Vec3 {
    // Often one number is the whole change, and adding to it keeps full turns.
    if is_plain(degrees, axis, angle) {
        let mut added = degrees;
        added[axis] += angle.to_degrees();
        return added;
    }
    let after = Quat::from_axis_angle(Vec3::AXES[axis], angle) * quat(degrees);
    // Otherwise take whichever way of writing the rotation is nearest.
    degrees_near(after, degrees)
}

fn length(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// From `p` to the segment from `a` to `b`.
fn distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let along = ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy).max(1e-6);
    let t = along.clamp(0.0, 1.0);
    length(p, [a[0] + dx * t, a[1] + dy * t])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Cube;

    /// Attached to nothing, and turning about its centre.
    fn alone(cube: &Cube) -> Placed {
        Placed {
            joint: cube.position,
            base: Quat::IDENTITY,
            cube: cube.clone(),
        }
    }

    #[test]
    fn a_drag_can_go_in_steps() {
        let placed = alone(&cube());
        let start = Vec3::new(1.1, 2.1, 3.1);
        let tip = |gizmo: &Gizmo, axis: usize| match gizmo.lines()[axis][..] {
            [_, tip] => tip,
            ref ring => ring[ring.len() / 2],
        };
        for (tool, step) in [(Tool::Move, 0.5), (Tool::Scale, 0.25), (Tool::Rotate, 15.0)] {
            let gizmo = Gizmo::new(tool, &placed, view());
            for axis in 0..3 {
                let at = tip(&gizmo, axis);
                let grab = gizmo.grab(at, start).unwrap();
                let to = [at[0] + 31.0, at[1] + 47.0];
                let (free, stepped) = (grab.drag(to), grab.drag_by(to, Some(step)));
                let share = stepped[axis] / step;
                if tool != Tool::Rotate {
                    assert!((share - share.round()).abs() < 1e-3, "{tool:?} {stepped}");
                }
                assert!((free - stepped).abs().max_element() <= step * 0.51 + 1e-3);
                let same = |i: usize| i == axis || stepped[i] == start[i];
                assert!(tool == Tool::Rotate || (0..3).all(same));
            }
        }
        // About one axis, the number itself is a whole step.
        let gizmo = Gizmo::new(Tool::Rotate, &placed, view());
        let at = tip(&gizmo, 1);
        let grab = gizmo.grab(at, Vec3::Y * 7.0).unwrap();
        let turned = grab.drag_by([at[0] + 40.0, at[1]], Some(15.0));
        assert!(
            (turned.y / 15.0).fract().abs() < 1e-3 && turned.y != 0.0,
            "{turned}"
        );
        assert_eq!((turned.x, turned.z), (0.0, 0.0));
    }

    #[test]
    fn the_middle_moves_over_the_ground_and_scales_every_way() {
        let placed = alone(&cube());
        let middle = view().project(placed.joint).unwrap();
        let gizmo = Gizmo::new(Tool::Move, &placed, view());
        let grab = gizmo.grab(middle, placed.joint).unwrap();
        assert_eq!(grab.axis(), Gizmo::MIDDLE);
        let to = placed.joint + Vec3::new(0.7, 0.0, -0.4);
        let went = grab.drag(view().project(to).unwrap());
        assert!(went.distance(to) < 1e-2, "{went}");
        let gizmo = Gizmo::new(Tool::Scale, &placed, view());
        let grab = gizmo.grab(middle, Vec3::new(1.0, 2.0, 3.0)).unwrap();
        let grown = grab.drag([middle[0] + GROWS, middle[1]]);
        assert!(grown.distance(Vec3::new(2.0, 4.0, 6.0)) < 1e-3, "{grown}");
        assert!(Gizmo::new(Tool::Rotate, &placed, view()).at(middle) != Some(Gizmo::MIDDLE));
    }

    #[test]
    fn handles_follow_what_an_object_is_attached_to() {
        let base = quat(Vec3::new(20.0, 50.0, 10.0));
        let placed = Placed {
            joint: Vec3::new(0.2, 0.8, 0.1),
            base,
            cube: cube(),
        };
        let start = Vec3::new(1.0, 2.0, 3.0);
        for axis in 0..3 {
            let gizmo = Gizmo::new(Tool::Move, &placed, view());
            let tip = *gizmo.lines()[axis].last().unwrap();
            let grab = gizmo.grab(tip, start).unwrap();
            let along = base * Vec3::AXES[axis];
            let to = placed.joint + along * (gizmo.length + 0.3);
            let moved = grab.drag(view().project(to).unwrap()) - start;
            let want = Vec3::AXES[axis] * 0.3;
            assert!(moved.distance(want) < 1e-2, "{moved} {want}");
        }
        // The turn a ring makes in the scene is about the axis it is drawn on.
        let turn = base * quat(turned(start, 1, 0.4));
        let want = Quat::from_axis_angle(base * Vec3::Y, 0.4) * base * quat(start);
        assert!(turn.dot(want).abs() > 0.9999);
    }

    fn view() -> View {
        View {
            camera: OrbitCamera::default(),
            size: [800.0, 600.0],
        }
    }

    fn cube() -> Cube {
        Cube {
            position: Vec3::new(0.3, 0.5, -0.2),
            rotation: quat(Vec3::new(10.0, 30.0, -20.0)),
            ..Cube::default()
        }
    }

    #[test]
    fn a_dragged_arrow_keeps_up_with_the_pointer() {
        let cube = cube();
        for axis in 0..3 {
            let gizmo = Gizmo::new(Tool::Move, &alone(&cube), view());
            let tip = *gizmo.lines()[axis].last().unwrap();
            let grab = gizmo.grab(tip, cube.position).unwrap();
            assert_eq!(grab.axis(), axis);
            assert!(grab.drag(tip).distance(cube.position) < 1e-3);
            let goal = cube.position + Vec3::AXES[axis] * 0.4;
            // Put the pointer where the tip will be once the cube is there.
            let world_tip = goal + Vec3::AXES[axis] * gizmo.length;
            let moved = grab.drag(view().project(world_tip).unwrap());
            assert!(moved.distance(goal) < 1e-2, "{moved} {goal}");
        }
    }

    #[test]
    fn panning_keeps_the_target_under_the_pointer() {
        let mut view = view();
        let was = view.camera.target;
        view.camera.pan(0.1, -0.05);
        let at = view.project(was).unwrap();
        // A tenth and a twentieth of 600 points, from the middle.
        assert!((at[0] - 460.0).abs() < 1.0, "{at:?}");
        assert!((at[1] - 270.0).abs() < 1.0, "{at:?}");
    }

    #[test]
    fn scaling_follows_the_objects_own_axis() {
        let cube = cube();
        let gizmo = Gizmo::new(Tool::Scale, &alone(&cube), view());
        let tip = *gizmo.lines()[0].last().unwrap();
        let grab = gizmo.grab(tip, Vec3::ONE).unwrap();
        let along = cube.position + cube.rotation * Vec3::X * gizmo.length * 2.0;
        let scaled = grab.drag(view().project(along).unwrap());
        assert!((scaled.x - 2.0).abs() < 1e-2, "{scaled}");
        assert_eq!((scaled.y, scaled.z), (1.0, 1.0));
        let through = cube.position - cube.rotation * Vec3::X * gizmo.length * 3.0;
        assert!(grab.drag(view().project(through).unwrap()).x > 0.0);
    }

    #[test]
    fn a_ring_turns_the_way_it_is_pulled() {
        let start = Vec3::ZERO;
        let flat = Cube::default();
        let gizmo = Gizmo::new(Tool::Rotate, &alone(&flat), view());
        let ring = &gizmo.lines()[1];
        let at = ring[RING / 2];
        let grab = gizmo.grab(at, start).unwrap();
        assert_eq!(grab.axis(), 1);
        // The front of a ring about Y, pulled right, turns towards +Y.
        let turned = grab.drag([at[0] + 40.0, at[1]]);
        assert!(turned.y > 5.0 && turned.x == 0.0 && turned.z == 0.0);
        assert!(grab.drag([at[0] + 4000.0, at[1]]).y > 360.0, "full turns");
    }

    #[test]
    fn turning_about_the_world_matches_the_rotation_it_makes() {
        for degrees in [Vec3::new(20.0, 70.0, -40.0), Vec3::new(-170.0, 85.0, 200.0)] {
            for axis in 0..3 {
                let after = turned(degrees, axis, 0.3);
                let want = Quat::from_axis_angle(Vec3::AXES[axis], 0.3) * quat(degrees);
                assert!(quat(after).dot(want).abs() > 0.9999, "{after}");
                assert!((after - degrees).abs().max_element() < 200.0, "{after}");
            }
        }
    }

    #[test]
    fn a_handle_that_points_at_the_viewer_is_left_out() {
        let mut view = view();
        view.camera.yaw = 0.0;
        view.camera.pitch = 0.0;
        let gizmo = Gizmo::new(Tool::Move, &alone(&Cube::default()), view);
        assert!(gizmo.lines()[2].is_empty());
        assert_eq!(gizmo.at([425.0, 300.0]), Some(0));
        assert_eq!(gizmo.at([400.0, 300.0]), Some(Gizmo::MIDDLE));
        assert_eq!(gizmo.at([10.0, 10.0]), None);
    }

    #[test]
    fn a_plane_scales_along_the_two_ways_it_has() {
        let plane = Cube {
            shape: Shape::Plane,
            ..cube()
        };
        let gizmo = Gizmo::new(Tool::Scale, &alone(&plane), view());
        assert_eq!(gizmo.lines().map(|l| l.is_empty()), [false, true, false]);
        let tip = *gizmo.lines()[2].last().unwrap();
        let grab = gizmo.grab(tip, Vec3::ONE).unwrap();
        assert!(grab.drag([tip[0] - 30.0, tip[1] + 20.0]).z != 1.0);
        let gizmo = Gizmo::new(Tool::Move, &alone(&plane), view());
        assert!(gizmo.lines().iter().all(|l| !l.is_empty()));
    }
}
