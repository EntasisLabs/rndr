//! Conservative pass selection for primitives and rigid triangle blocks. A camera miss is
//! never evidence of a shadow miss. Custom meshes and deforming skins keep
//! their normal paths because the unit box doesn't bound them.

use crate::lamps::{Casts, Task};
use crate::scene::{Cube, Shape};
use crate::shadow::{CascadeSet, CASCADE_COUNT};
use glam::{Mat4, Vec4};

// Only dirty lamp maps need submissions. A part may miss the camera and every
// directional cascade and still be the occluder for a local light.
pub(crate) fn lamp_masks(tasks: &[Task], cubes: usize) -> Vec<u64> {
    const _: () = assert!(crate::lamps::MOST_VIEWS <= u64::BITS as usize);
    if tasks.is_empty() {
        return Vec::new();
    }
    let mut masks = vec![0; cubes];
    for task in tasks {
        for &what in &task.what {
            if let Casts::Cube(index) = what {
                masks[index] |= 1u64 << task.layer;
            }
        }
    }
    masks
}

pub(crate) struct Views {
    camera: Frustum,
    shadows: [Option<Frustum>; CASCADE_COUNT],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Visibility {
    pub camera: bool,
    shadows: u8,
}

impl Visibility {
    pub fn any(self) -> bool {
        self.camera || self.shadows != 0
    }
    pub fn casts(self, layer: usize) -> bool {
        self.shadows & (1 << layer) != 0
    }
}

impl Views {
    pub fn new(camera: Mat4, shadows: Option<&CascadeSet>) -> Self {
        Self {
            camera: Frustum::new(camera),
            shadows: std::array::from_fn(|i| {
                shadows
                    .filter(|s| i < s.active)
                    .map(|s| Frustum::new(s.cascades[i].matrix))
            }),
        }
    }

    pub fn visibility(&self, cube: &Cube) -> Visibility {
        let bounds = match cube.shape {
            Shape::Made(_) => None,
            Shape::Bone => {
                return Visibility {
                    camera: false,
                    shadows: 0,
                }
            }
            Shape::Plane | Shape::Sphere | Shape::Cylinder | Shape::Cube => {
                Some(Bounds::new(cube.model()))
            }
        };
        self.classify(bounds)
    }

    /// Transform a block of rigid vertices once, for every view of this frame.
    pub(crate) fn block(&self, model: Mat4, low: glam::Vec3, high: glam::Vec3) -> Visibility {
        let center = (low + high) * 0.5;
        let extent = (high - low) * 0.5;
        let reach = |v: glam::Vec3| {
            model.x_axis.abs() * v.x + model.y_axis.abs() * v.y + model.z_axis.abs() * v.z
        };
        // Allow for cancellation when a large local offset is translated back to the origin.
        let margin = (reach(low.abs().max(high.abs())) + model.w_axis.abs()) * (64. * f32::EPSILON);
        let bounds = Bounds {
            center: model * center.extend(1.),
            half: reach(extent) + margin,
        };
        self.classify(Some(bounds))
    }

    fn classify(&self, bounds: Option<Bounds>) -> Visibility {
        let visible = |view: &Frustum| bounds.as_ref().is_none_or(|b| view.intersects(b));
        let mut shadows = 0;
        for (i, light) in self.shadows.iter().enumerate() {
            if light.as_ref().is_some_and(visible) {
                shadows |= 1 << i;
            }
        }
        Visibility {
            camera: visible(&self.camera),
            shadows,
        }
    }
}

struct Bounds {
    center: Vec4,
    half: Vec4,
}

impl Bounds {
    fn new(model: Mat4) -> Self {
        // World-space enclosure, including negative scales and a little
        // slack for the trigonometry in procedural vertex generation.
        let half = (model.x_axis.abs() + model.y_axis.abs() + model.z_axis.abs()) * 0.5001;
        Self {
            center: model.w_axis,
            half,
        }
    }
}

struct Frustum {
    planes: [Vec4; 6],
    error: Vec4,
}

impl Frustum {
    fn new(matrix: Mat4) -> Self {
        let [x, y, z, w] = [0, 1, 2, 3].map(|i| matrix.row(i));
        Self {
            // WebGPU clip volume is [-w,w] in x/y and [0,w] in z.
            planes: [w + x, w - x, w + y, w - y, z, w - z],
            // Bound cancellation even on the far plane, where w-z can
            // be tiny compared to either of the original matrix rows.
            error: (x.abs() + y.abs() + z.abs() + w.abs()) * (64.0 * f32::EPSILON),
        }
    }

    fn intersects(&self, b: &Bounds) -> bool {
        let margin = self.error.dot(b.center.abs() + b.half) + 1e-5;
        !self
            .planes
            .iter()
            .any(|p| p.dot(b.center) + p.abs().dot(b.half) < -margin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Quat, Vec3};

    #[test]
    fn dirty_lamp_layers_keep_separate_caster_sets() {
        let tasks = [
            Task {
                layer: 0,
                what: vec![Casts::Cube(1), Casts::Skin(2)],
            },
            Task {
                layer: 35,
                what: vec![Casts::Cube(1), Casts::Cube(2), Casts::Terrain],
            },
        ];
        assert_eq!(lamp_masks(&tasks, 3), [0, (1 << 35) | 1, 1 << 35]);
        assert!(lamp_masks(&[], 3).is_empty());
    }

    #[test]
    fn clipping_keeps_edges_and_rejects_only_whole_boxes() {
        let f = Frustum::new(Mat4::IDENTITY);
        let sees = |center| f.intersects(&Bounds::new(Mat4::from_translation(center)));
        assert!(sees(Vec3::new(1.5, 0., 0.5)));
        assert!(sees(Vec3::new(0., 0., -0.5)));
        assert!(sees(Vec3::new(0., 0., 1.5)));
        assert!(sees(Vec3::NAN));
        for v in [Vec3::X, Vec3::Y, Vec3::Z] {
            for sign in [-1., 1.] {
                assert!(!sees(Vec3::Z * 0.5 + v * sign * 2.));
            }
        }
        let reflected = Mat4::from_scale_rotation_translation(
            Vec3::new(-4., 1., 1.),
            Quat::from_rotation_z(0.8),
            Vec3::new(2., 0., 0.5),
        );
        assert!(f.intersects(&Bounds::new(reflected)));
    }

    #[test]
    fn shadows_have_their_own_clip_volumes() {
        let mut views = Views::new(Mat4::IDENTITY, None);
        let cube = Cube {
            position: Vec3::new(4., 0., 0.5),
            ..Default::default()
        };
        assert!(!views.visibility(&cube).any());
        views.shadows[1] = Some(Frustum::new(Mat4::from_translation(-Vec3::X * 4.)));
        let visible = views.visibility(&cube);
        let rigid = views.block(cube.model(), Vec3::splat(-0.5), Vec3::splat(0.5));
        assert_eq!(visible, rigid);
        assert!(!visible.camera && visible.any() && visible.casts(1) && !visible.casts(0));
    }
}
