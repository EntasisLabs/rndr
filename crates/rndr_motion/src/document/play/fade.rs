//! What is between the camera and the player lets the player be seen.
//!
//! Walls don't need it, since the camera stays on this side of them.

use super::*;

/// How much is left of what is in the way.
const LEFT: f32 = 0.22;
/// How fast that comes and goes.
const SOON: f32 = 9.0;

impl Play {
    /// Fade what hides a part of the player, and bring back what doesn't any more.
    pub(super) fn fade(&mut self, passed: f32) {
        let eye = self.camera.eye();
        let seen: Vec<([Vec3; 2], f32)> = self
            .here()
            .into_iter()
            .flat_map(|at| {
                let (feet, hero) = (self.stands(at), &self.heroes[at]);
                let side = Vec3::Y.cross(eye - feet).normalize_or_zero() * hero.wide * 0.8;
                [0.1, 0.5, 0.9].map(|up| {
                    let at = feet + Vec3::Y * hero.tall * up;
                    ([at - side, at + side], hero.wide)
                })
            })
            .collect();
        let frame = self.shown();
        let places = self.stage.places(frame);
        let near = 1.0 - (-SOON * passed).exp();
        for object in &self.stage.objects {
            let is_loose = self.bodies.as_ref().is_some_and(|b| b.has(object.id));
            let is_wall = !is_loose && self.stage.role(object.id).is_solid();
            if is_wall || self.walkers.contains(&object.id) {
                continue;
            }
            let cube = self.stage.place(object, frame, &places).cube;
            let ways = seen
                .iter()
                .flat_map(|(sides, wide)| sides.map(|at| (at - eye, *wide)));
            let hides = ways.into_iter().any(|(way, wide)| {
                let hit = cube.hit(eye, way.normalize_or_zero());
                // Not what the player only touches.
                hit.is_some_and(|(_, _, far)| far < way.length() - wide)
            });
            let now = self.faded.get(&object.id).copied().unwrap_or(1.0);
            let new = now + (if hides { LEFT } else { 1.0 } - now) * near;
            if new > 0.99 {
                self.faded.remove(&object.id);
            } else {
                self.faded.insert(object.id, new);
            }
        }
    }

    pub(super) fn show_faded(&self, scene: &mut Scene3d) {
        if self.faded.is_empty() {
            return;
        }
        for (at, object) in self.stage.objects.iter().enumerate() {
            if let Some(left) = self.faded.get(&object.id) {
                scene.cubes[at].look.opacity *= left;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{stage, STILL};
    use super::*;
    use crate::Project;

    #[test]
    fn what_is_before_the_camera_fades_and_comes_back() {
        let at = |z| (Vec3::new(0.0, 0.7, z), Vec3::splat(1.4));
        for role in [Role::Loose, Role::Scenery] {
            check(stage(&[at(-1.8), at(1.8)]), role);
        }
    }

    fn check(mut project: Project, role: Role) {
        let ids: Vec<_> = project.document().objects().iter().map(|o| o.id).collect();
        for id in &ids[1..] {
            project.edit(Edit::SetRole(*id, role)).unwrap();
        }
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        let wait = |play: &mut Play| {
            for _ in 0..60 {
                play.step(Duration::from_millis(16), STILL);
            }
            let scene = play.scene();
            [1, 2].map(|at| scene.cubes[at].look.opacity)
        };
        let [behind, ahead] = wait(&mut play);
        assert!(behind < 0.3 && ahead == 1.0, "{behind} {ahead}");
        play.look(std::f32::consts::PI, 0.0);
        let [behind, ahead] = wait(&mut play);
        assert!(behind == 1.0 && ahead < 0.3, "{behind} {ahead}");
    }
}
