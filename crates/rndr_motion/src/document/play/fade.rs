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
/// Parts of a hero: how far to the side, in their half widths, and how high up, in
/// their heights. They are well inside of the body, or a thing would fade because it is in
/// front of the air beside it. No two are above each other, so a thin post hides one.
const PARTS: [(&str, f32, f32); 7] = [
    ("head", 0.0, 0.92),
    ("left shoulder", -0.69, 0.76),
    ("right shoulder", 0.69, 0.76),
    ("left hip", -0.47, 0.48),
    ("right hip", 0.47, 0.48),
    ("left knee", -0.25, 0.22),
    ("right knee", 0.25, 0.22),
];
/// How many of them have to be hidden. That is when about a fifth of someone is.
const ENOUGH: u32 = 2;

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

/// Something between the camera and a hero, which [`Play::hides`] tells of.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Hides {
    /// The thing. Of one from a file it is the first bone.
    pub what: ObjectId,
    /// The hero.
    pub who: ObjectId,
    /// Which parts of them can't be seen for it, such as `"head"` or `"left knee"`, out of
    /// seven. Left is left in the picture.
    pub parts: Vec<&'static str>,
    /// Whether it fades for that. With only a small part of a hero hidden, nothing does.
    pub fades: bool,
    /// How much of it is left in the picture, from 0 to 1. It gets there little by little.
    pub left: f32,
}

/// A line from the eye to a part of a hero.
struct Ray {
    way: Vec3,
    /// What it meets before that hides the hero, and isn't only touched.
    far: f32,
}

/// What is looked for of one hero.
struct Seen {
    who: ObjectId,
    feet: Vec3,
    looks: [Ray; PARTS.len()],
}

/// Something that hides parts of a hero.
struct Cover {
    what: ObjectId,
    /// Which one of those that are looked for.
    of: usize,
    /// A bit for each of [`PARTS`].
    parts: u32,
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
        let (_, covers) = self.covers();
        let hide: HashSet<ObjectId> = { covers.iter() }
            .filter(|cover| is_hidden(cover.of, &covers))
            .map(|cover| cover.what)
            .collect();
        let near = 1.0 - (-SOON * passed).exp();
        let mut left = Left::new();
        for id in hide
            .iter()
            .chain(before.keys().filter(|id| !hide.contains(id)))
        {
            let was = before.get(id).copied().unwrap_or(1.0);
            let new = was + (if hide.contains(id) { LEFT } else { 1.0 } - was) * near;
            if new <= 0.99 {
                left.insert(*id, new);
            }
        }
        left
    }

    /// What is between the camera and the heroes now, for a game to find out why something
    /// fades. A thing is in it once for each hero that it hides a part of.
    ///
    /// Things fade when enough of a hero is hidden, by one or by several of them. Walls and
    /// all else that is [solid](Role::is_solid) is left out, since it doesn't fade: the
    /// camera stays on this side of it. It is for where the camera is now, so ask after
    /// the last [`view_from`](Self::view_from).
    pub fn hides(&self) -> Vec<Hides> {
        let left = self.left();
        let (seen, covers) = self.covers();
        let hides = covers.iter().map(|cover| Hides {
            what: cover.what,
            who: seen[cover.of].who,
            parts: { PARTS.iter().enumerate() }
                .filter(|(at, _)| cover.parts & 1 << at != 0)
                .map(|(_, (name, ..))| *name)
                .collect(),
            fades: is_hidden(cover.of, &covers),
            left: left.get(&cover.what).copied().unwrap_or(1.0),
        });
        hides.collect()
    }

    /// The heroes who are looked for, and everything that hides a part of them.
    fn covers(&self) -> (Vec<Seen>, Vec<Cover>) {
        let eye = self.films().eye();
        let here = self.here().into_iter();
        let seen: Vec<Seen> = here.map(|at| self.seen(at, eye)).collect();
        let frame = self.shown();
        let places = self.stage.places(frame);
        let models = self.models();
        let mut covers = Vec::new();
        for object in &self.stage.objects {
            let is_loose = self.bodies.as_ref().is_some_and(|b| b.has(object.id));
            let is_wall = !is_loose && self.stage.role(object.id).is_solid();
            if is_wall || self.walkers.contains(&object.id) || self.is_filmed(object.id) {
                continue;
            }
            let cube = self.stage.place(object, frame, &places).cube;
            let model = models.get(&object.id).copied();
            for (of, seen) in seen.iter().enumerate() {
                let parts = match model {
                    Some(model) => model_hides(model, &cube, eye, seen),
                    None => seen.parts(|look| {
                        let hit = cube.hit(eye, look.way);
                        hit.is_some_and(|(_, _, far)| far < look.far)
                    }),
                };
                if parts != 0 {
                    let what = object.id;
                    covers.push(Cover { what, of, parts });
                }
            }
        }
        (seen, covers)
    }

    /// The things from files that are all one piece, by their only bone.
    pub(super) fn models(&self) -> HashMap<ObjectId, &Model> {
        let whole = self.stage.characters.iter();
        let whole = whole.filter(|c| c.bones.len() == 1);
        whole.map(|c| (c.bones[0], &*c.model)).collect()
    }

    /// The parts of a hero, from the eye.
    fn seen(&self, at: usize, eye: Vec3) -> Seen {
        let (feet, hero) = (self.stands(at), &self.heroes[at]);
        // Someone who lies there is only as high as they are wide.
        let tall = if self.limp(at) {
            hero.wide * 2.0
        } else {
            hero.tall
        };
        let side = Vec3::Y.cross(eye - feet).normalize_or_zero() * hero.wide;
        let looks = PARTS.map(|(_, aside, up)| {
            let at = feet + side * aside + Vec3::Y * tall * up;
            Ray {
                way: (at - eye).normalize_or_zero(),
                far: at.distance(eye) - hero.wide,
            }
        });
        let who = hero.player;
        Seen { who, feet, looks }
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

impl Seen {
    /// Which parts something `hides`, with a bit for each.
    fn parts(&self, hides: impl Fn(&Ray) -> bool) -> u32 {
        let looks = self.looks.iter().enumerate();
        looks.fold(0, |all, (at, look)| all | u32::from(hides(look)) << at)
    }
}

/// Whether enough of a hero is hidden, by all there is in front of them.
fn is_hidden(of: usize, covers: &[Cover]) -> bool {
    let on = covers.iter().filter(|cover| cover.of == of);
    on.fold(0, |all, cover| all | cover.parts).count_ones() >= ENOUGH
}

/// Which parts of someone are hidden by a thing from a file, whose only bone is at `cube`.
fn model_hides(model: &Model, cube: &Cube, eye: Vec3, seen: &Seen) -> u32 {
    let Some(sight) = model.sight().filter(|_| cube.scale.min_element() > 0.0) else {
        return 0;
    };
    let inside = cube.model().inverse();
    let start = inside.transform_point3(eye);
    // A whole street can come as one thing. Whoever is in it with the camera would have
    // all of it vanish at each corner.
    let is_in = |at: Vec3| at.x.abs() <= 0.5 && at.z.abs() <= 0.5;
    if is_in(start) && is_in(inside.transform_point3(seen.feet)) {
        return 0;
    }
    // Its length stays that of the world, so `far` does too.
    seen.parts(|look| sight.meets(start, inside.transform_vector3(look.way), look.far))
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

    /// Two heroes who stand on both sides of a vending machine, with the view of a game
    /// where it faded.
    fn market(role: Role) -> Play {
        let mut project = Project::default();
        for (name, tall) in [("Teo", 1.91), ("Nix", 1.75)] {
            let mut body = Object::cube(name, Color::WHITE);
            body.scale = Track::new(Vec3::new(tall * 0.32, tall, tall * 0.32));
            body.role = Role::Hero;
            project.add(body).unwrap();
        }
        let mut machine = Object::cube("Machine", Color::WHITE).at(Vec3::new(9.5, 0.92, 4.5));
        machine.scale = Track::new(Vec3::new(1.06, 1.84, 0.77));
        machine.role = role;
        project.add(machine).unwrap();
        Play::new(project.document(), None, 0.0).unwrap()
    }

    fn see(play: &mut Play, eye: [f32; 3], feet: [[f32; 3]; 2]) -> Vec<Hides> {
        for (hero, feet) in play.heroes.iter_mut().zip(feet) {
            (hero.feet, hero.was) = (feet.into(), feet.into());
        }
        let middle = Vec3::from(feet[0]).lerp(feet[1].into(), 0.5) + Vec3::Y * 0.9;
        play.camera = OrbitCamera::looking(eye.into(), middle);
        play.hides()
    }

    #[test]
    fn a_thing_beside_someone_does_not_fade() {
        let mut play = market(Role::Scenery);
        let [teo, nix] = [[10.558, 0.0, 4.408], [8.422, 0.0, 4.453]];
        // The camera has come to rest, and the machine is in front of nobody.
        assert_eq!(see(&mut play, [8.793, 6.297, 2.55], [teo, nix]), []);
        // Of Nix, only a leg is behind it.
        for hides in see(&mut play, [10.333, 6.316, 2.668], [teo, nix]) {
            assert!(!hides.fades && hides.left == 1.0, "{hides:?}");
        }
    }

    #[test]
    fn it_says_what_hides_whom() {
        let mut play = market(Role::Scenery);
        let [teo, nix] = [[10.558, 0.0, 4.439], [8.422, 0.0, 4.453]];
        let hides = see(&mut play, [7.545, 6.157, 3.115], [teo, nix]);
        let [hides] = &hides[..] else {
            panic!("{hides:?}");
        };
        assert_eq!(play.name_of(hides.what), Some("Machine"));
        assert_eq!(play.name_of(hides.who), Some("Teo"));
        assert!(hides.fades && hides.parts.len() >= 2, "{hides:?}");
        assert!(hides.parts.contains(&"right knee") && !hides.parts.contains(&"head"));
        // What is solid stays as it is.
        let mut play = market(Role::Solid);
        assert_eq!(see(&mut play, [7.545, 6.157, 3.115], [teo, nix]), []);
    }

    #[test]
    fn a_thin_post_stays_and_boards_beside_each_other_fade() {
        let fades = |boards: &[f32], wide: f32| {
            let mut project = Project::default();
            let mut body = Object::cube("Hero", Color::WHITE).at(Vec3::Y * 0.9);
            body.scale = Track::new(Vec3::new(0.576, 1.8, 0.576));
            project.add(body).unwrap();
            for x in boards {
                let mut board = Object::cube("Board", Color::WHITE).at(Vec3::new(*x, 1.0, -1.5));
                board.scale = Track::new(Vec3::new(wide, 2.6, 0.03));
                board.role = Role::Scenery;
                project.add(board).unwrap();
            }
            let mut play = Play::new(project.document(), None, 0.0).unwrap();
            play.camera = OrbitCamera::looking(Vec3::new(0.0, 1.0, -9.0), Vec3::Y);
            play.hides().iter().filter(|hides| hides.fades).count()
        };
        for at in -10..=10 {
            assert_eq!(fades(&[at as f32 * 0.02], 0.04), 0, "{at}");
        }
        // Each hides too little of someone by itself.
        let boards = [-0.17, -0.11, 0.0, 0.11, 0.17];
        assert_eq!(fades(&boards, 0.05), 5);
    }
}
