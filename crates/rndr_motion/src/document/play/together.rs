//! What several heroes share: the camera, and the room between them.

use super::enemies::apart;
use super::*;
use crate::model::Model;
use crate::scene::Cube;

/// How far a hero gets from the middle of all of them, in heights. All have to fit in
/// the picture.
const LEASH: f32 = 4.5;
/// How much further away the camera is for each unit that they are from their middle.
const ROOM: f32 = 1.35;
/// How far the camera stays away from a wall.
const WALL: f32 = 0.12;
/// Seconds that a shake takes to be half as strong.
const CALMS: f32 = 0.12;

impl Play {
    /// Have the camera stay where it is from the heroes: `[-9, 4, 0]` is 9 to their right
    /// when they look along +Z, and 4 up. It goes along with them, further away when they
    /// are apart, and doesn't turn any more. `None` has it be as at first.
    ///
    /// It can be called several times, before or after a [`step`](Self::step). What
    /// fades because it hides a hero does so for where the camera is in the end.
    pub fn view_from(&mut self, offset: Option<Vec3>) {
        let offset = offset.filter(|off| off.is_finite() && off.length() > 0.1);
        self.fixed = offset;
        self.look_at_all(None);
    }

    /// Shake the picture for a moment. 1 is a lot.
    pub fn shake(&mut self, much: f32) {
        if much.is_finite() {
            self.shakes = self.shakes.max(much.clamp(0.0, 2.0));
        }
    }

    /// Where the camera is, which is nearer to people while they talk.
    pub(super) fn films(&self) -> OrbitCamera {
        self.talk.shot.unwrap_or(self.camera)
    }

    /// Where the camera is now.
    pub(super) fn shaken(&self) -> OrbitCamera {
        let mut camera = self.films();
        let much = self.shakes * self.shakes * self.lead().tall * 0.06;
        if much > 1e-4 {
            let now = self.sparks.now();
            let [across, up] = [(now * 61.0).sin(), (now * 47.0 + 1.0).sin()];
            let [_, right] = self.ways();
            camera.target += (right * across + Vec3::Y * up) * much;
        }
        camera
    }

    /// Have the camera look at the heroes, with nothing in between.
    pub(super) fn follow(&mut self, passed: f32, controls: &[Controls]) {
        self.shakes *= 0.5_f32.powf(passed / CALMS);
        let near = |rate: f32| 1.0 - (-rate * passed).exp();
        self.turned += passed;
        if self.heroes.len() > 1 || self.fixed.is_some() {
            self.look_at_all(Some(near(5.0)));
            return;
        }
        let limp = self.limp(0);
        if !limp && controls[0].go != Vec2::ZERO && self.turned > HANDS_OFF {
            // It comes round to behind the hero, unless they walk toward it.
            let behind = wrap(self.heroes[0].facing + std::f32::consts::PI - self.camera.yaw);
            self.camera.yaw += behind.sin() * passed * 0.8;
        }
        let (high, soon) = if limp { (0.3, 4.0) } else { (EYES, 14.0) };
        let eyes = self.stands(0) + Vec3::Y * self.heroes[0].tall * high;
        let up = self.camera.target.y;
        // Stairs don't shake it.
        self.camera.target = eyes.with_y(up + (eyes.y - up) * near(soon));

        let from = self.camera.target;
        let back = (self.camera.eye() - from).normalize_or_zero();
        let mut room = self.away;
        if back.y < 0.0 {
            room = room.min((from.y - 0.08) / -back.y);
        }
        let room = self.room(from, back, room).max(self.heroes[0].tall * 0.25);
        let away = self.camera.distance;
        // In at once, or it would see through a wall, and out slowly.
        self.camera.distance = room.min(away + (room - away) * near(4.0));
    }

    /// How far it is from there to a wall, but no more than `room`.
    fn room(&self, from: Vec3, back: Vec3, room: f32) -> f32 {
        self.room_but(from, back, room, &HashSet::new())
    }

    /// The same, but for what `own` has.
    pub(super) fn room_but(
        &self,
        from: Vec3,
        back: Vec3,
        mut room: f32,
        own: &HashSet<ObjectId>,
    ) -> f32 {
        let frame = self.shown();
        let places = self.stage.places(frame);
        let models = self.models();
        // What tumbles past would shake it.
        let is_wall = |id| {
            let bodies = self.bodies.as_ref();
            self.stage.role(id).is_solid() && bodies.is_none_or(|bodies| !bodies.has(id))
        };
        for object in self
            .stage
            .objects
            .iter()
            .filter(|o| !self.walkers.contains(&o.id) && !own.contains(&o.id) && is_wall(o.id))
        {
            let cube = self.stage.place(object, frame, &places).cube;
            // What nobody sees hides nothing.
            let is_seen = object.look.is_none_or(|look| look.opacity > 0.0);
            if !is_seen {
                continue;
            }
            let far = match models.get(&object.id) {
                Some(model) => model_hit(model, &cube, from, back, room),
                None => cube.hit(from, back).map(|(_, _, far)| far),
            };
            if let Some(far) = far {
                room = room.min(far - WALL);
            }
        }
        room
    }

    /// Have all heroes be in the picture, `along` the way from how it is now, or at once.
    pub(super) fn look_at_all(&mut self, along: Option<f32>) {
        if self.heroes.len() < 2 && self.fixed.is_none() {
            return;
        }
        let here = self.here();
        let shown = here
            .iter()
            .filter(|at| self.heroes[**at].health != Health::Out);
        let mut shown: Vec<usize> = shown.copied().collect();
        if shown.is_empty() {
            shown = here;
        }
        let eyes = shown
            .iter()
            .map(|at| self.stands(*at) + Vec3::Y * self.heroes[*at].tall * 0.5);
        let eyes: Vec<Vec3> = eyes.collect();
        let [low, high] = [Vec3::min, Vec3::max].map(|pick| {
            let all = eyes.iter().copied().reduce(pick);
            all.unwrap_or_default()
        });
        let target = (low + high) * 0.5;
        let spread = (high - low).length() * 0.5;
        let mut away = self.away;
        if let Some(off) = self.fixed {
            away = off.length();
            self.camera.yaw = off.x.atan2(off.z);
            self.camera.pitch = off.with_y(0.0).length().atan2(off.y);
            self.camera.pitch = std::f32::consts::FRAC_PI_2 - self.camera.pitch;
        }
        away += spread * ROOM;
        if self.fixed.is_none() {
            let back = (self.camera.eye() - self.camera.target).normalize_or_zero();
            let least = self.lead().tall * 1.5;
            away = self.room(target, back, away).max(least);
        }
        let along = along.unwrap_or(1.0);
        self.camera.target = self.camera.target.lerp(target, along);
        self.camera.distance += (away - self.camera.distance) * along;
    }

    /// Move a hero `off` out of someone's way.
    pub(super) fn shift(&mut self, at: usize, off: Vec3, solids: &[Solid]) {
        if off == Vec3::ZERO {
            return;
        }
        let hero = &mut self.heroes[at];
        hero.feet += off;
        let way = off.normalize();
        hero.speed -= way * hero.speed.dot(way).min(0.0);
        self.push(at, solids);
    }

    /// Have a hero stand in nobody else, and not get too far from the others.
    pub(super) fn stay_near(&mut self, at: usize, solids: &[Solid]) {
        let others = self.here().into_iter().filter(|other| *other != at);
        let others: Vec<usize> = others.filter(|at| self.heroes[*at].is_up()).collect();
        if others.is_empty() {
            return;
        }
        let hero = &self.heroes[at];
        let size = |hero: &Hero| (hero.feet, hero.tall, hero.wide);
        let off = others
            .iter()
            .map(|other| apart(size(hero), size(&self.heroes[*other])) * 0.5);
        let mut off: Vec3 = off.sum();
        let sum: Vec3 = others.iter().map(|other| self.heroes[*other].feet).sum();
        let from = sum / others.len() as f32;
        // Twice as far from the others is as far from the middle.
        let most = LEASH * 2.0 * hero.tall;
        let [was, now] = [hero.was, hero.feet].map(|at| (at - from).with_y(0.0));
        if now.length() > most && now.length() > was.length() {
            off -= now.normalize() * (now.length() - was.length().max(most));
        }
        self.shift(at, off, solids);
    }
}

/// How far it is to a thing from a file whose only bone is at `cube`, when that takes
/// away from `room`.
fn model_hit(model: &Model, cube: &Cube, from: Vec3, way: Vec3, room: f32) -> Option<f32> {
    let sight = model.sight().filter(|_| cube.scale.min_element() > 0.0)?;
    let inside = cube.model().inverse();
    let [start, step] = [inside.transform_point3(from), inside.transform_vector3(way)];
    sight.nearest(start, step, room + WALL)
}

#[cfg(test)]
mod tests;
