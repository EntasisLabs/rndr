//! What is between the camera and the player lets the player be seen.
//!
//! Walls don't need it, since the camera stays on this side of them.

use std::sync::{Arc, Mutex};

use super::*;
use crate::model::Model;
use crate::scene::Cube;

/// How much is left of what is in the way.
const LEFT: f32 = 0.22;
/// How fast that comes and goes.
const SOON: f32 = 9.0;

/// How much is left of each thing. What isn't in it is all seen.
type Left = HashMap<ObjectId, f32>;

/// How much is seen of what is in front of the camera.
///
/// It is found out when it is shown, and always from how it was before the step. So it
/// is right for wherever the camera went after the step, and trying out views in between
/// adds nothing up.
#[derive(Default)]
pub(super) struct Faded {
    before: Left,
    /// How long the step was.
    passed: f32,
    /// How it is from the view it was last shown from.
    now: Mutex<Option<(OrbitCamera, Arc<Left>)>>,
}

/// A line from the eye to a part of a hero.
struct Ray {
    way: Vec3,
    /// What it meets before that hides the hero, and isn't only touched.
    far: f32,
}

/// What is looked for of one hero.
struct Seen {
    feet: Vec3,
    looks: [Ray; 6],
}

impl Play {
    /// A step begins, so what was shown last is how it was before that.
    pub(super) fn fade(&mut self, passed: f32) {
        let shown = self.faded.now.get_mut().unwrap_or_else(|e| e.into_inner());
        let now = shown.take().map(|(_, now)| now);
        // Nobody looked at the last one, but it went by all the same.
        let now = now.unwrap_or_else(|| Arc::new(self.fades()));
        self.faded.before = Arc::unwrap_or_clone(now);
        self.faded.passed = passed;
    }

    /// How much is left of everything from where the camera is now. A shake doesn't
    /// count, or things would flicker.
    fn left(&self) -> Arc<Left> {
        let mut now = self.faded.now.lock().unwrap_or_else(|e| e.into_inner());
        match &*now {
            Some((from, left)) if *from == self.films() => Arc::clone(left),
            _ => {
                let left = Arc::new(self.fades());
                *now = Some((self.films(), Arc::clone(&left)));
                left
            }
        }
    }

    /// Fade what hides a part of a hero, and bring back what doesn't any more.
    fn fades(&self) -> Left {
        let Faded { before, passed, .. } = &self.faded;
        if *passed <= 0.0 {
            return before.clone();
        }
        let eye = self.films().eye();
        let seen: Vec<Seen> = self
            .here()
            .into_iter()
            .map(|at| self.seen(at, eye))
            .collect();
        let frame = self.shown();
        let places = self.stage.places(frame);
        let models = self.models();
        let near = 1.0 - (-SOON * passed).exp();
        let mut left = Left::new();
        for object in &self.stage.objects {
            let is_loose = self.bodies.as_ref().is_some_and(|b| b.has(object.id));
            let is_wall = !is_loose && self.stage.role(object.id).is_solid();
            if is_wall || self.walkers.contains(&object.id) || self.is_filmed(object.id) {
                continue;
            }
            let cube = self.stage.place(object, frame, &places).cube;
            let hides = match models.get(&object.id) {
                Some(model) => model_hides(model, &cube, eye, &seen),
                None => seen.iter().flat_map(|seen| &seen.looks).any(|look| {
                    let hit = cube.hit(eye, look.way);
                    hit.is_some_and(|(_, _, far)| far < look.far)
                }),
            };
            let was = before.get(&object.id).copied().unwrap_or(1.0);
            let new = was + (if hides { LEFT } else { 1.0 } - was) * near;
            if new <= 0.99 {
                left.insert(object.id, new);
            }
        }
        left
    }

    /// The things from files that are all one piece, by their only bone.
    pub(super) fn models(&self) -> HashMap<ObjectId, &Model> {
        let whole = self.stage.characters.iter();
        let whole = whole.filter(|c| c.bones.len() == 1);
        whole.map(|c| (c.bones[0], &*c.model)).collect()
    }

    /// Both sides of a hero, low, halfway and high up.
    fn seen(&self, at: usize, eye: Vec3) -> Seen {
        let (feet, hero) = (self.stands(at), &self.heroes[at]);
        let side = Vec3::Y.cross(eye - feet).normalize_or_zero() * hero.wide * 0.8;
        let looks = [0.1, 0.5, 0.9].map(|up| {
            let at = feet + Vec3::Y * hero.tall * up;
            [at - side, at + side].map(|at| Ray {
                way: (at - eye).normalize_or_zero(),
                far: at.distance(eye) - hero.wide,
            })
        });
        let [[a, b], [c, d], [e, f]] = looks;
        Seen {
            feet,
            looks: [a, b, c, d, e, f],
        }
    }

    pub(super) fn show_faded(&self, scene: &mut Scene3d) {
        let faded = self.left();
        if faded.is_empty() {
            return;
        }
        for (at, object) in self.stage.objects.iter().enumerate() {
            if let Some(left) = faded.get(&object.id) {
                scene.cubes[at].look.opacity *= left;
            }
        }
    }
}

/// Whether a thing from a file, whose only bone is at `cube`, hides a part of someone.
fn model_hides(model: &Model, cube: &Cube, eye: Vec3, seen: &[Seen]) -> bool {
    let Some(sight) = model.sight().filter(|_| cube.scale.min_element() > 0.0) else {
        return false;
    };
    let inside = cube.model().inverse();
    let start = inside.transform_point3(eye);
    // A whole street can come as one thing. Whoever is in it with the camera would have
    // all of it vanish at each corner.
    let is_in = |at: Vec3| at.x.abs() <= 0.5 && at.z.abs() <= 0.5;
    seen.iter()
        .filter(|seen| !(is_in(start) && is_in(inside.transform_point3(seen.feet))))
        .flat_map(|seen| &seen.looks)
        // Its length stays that of the world, so `far` does too.
        .any(|look| sight.meets(start, inside.transform_vector3(look.way), look.far))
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
