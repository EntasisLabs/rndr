//! What a map or a sight has to know: the level from above, and who is in the middle of the
//! picture.

use super::*;

/// How many steps a round thing has on a map.
const ROUND: usize = 20;
/// How long the last news are kept.
const NEWS: usize = 24;

/// Something solid as it is seen from above, for a map.
#[derive(Clone, Debug, PartialEq)]
pub struct Footprint {
    /// Its corners one after the other, in metres along X and Z.
    pub outline: Vec<Vec2>,
    /// How high its lowest and its highest point are.
    pub ends: [f32; 2],
    /// Its colour.
    pub color: Color,
}

/// Something that happened, for a list on screen. See [`Play::add_news`].
#[derive(Clone, Debug, PartialEq)]
pub struct NewsItem {
    /// What kind of news it is.
    pub kind: String,
    /// What to say about it.
    pub words: String,
    /// When it was, in [seconds](Score::seconds) of the game.
    pub at: f32,
}

/// The corners of what is around all of these.
fn around(mut points: Vec<Vec2>) -> Vec<Vec2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup_by(|a, b| a.distance_squared(*b) < 1e-8);
    if points.len() < 3 {
        return points;
    }
    let half = |points: &mut dyn Iterator<Item = Vec2>| {
        let mut side: Vec<Vec2> = Vec::new();
        for point in points {
            while let [.., a, b] = side[..] {
                if (b - a).perp_dot(point - a) > 0.0 {
                    break;
                }
                side.pop();
            }
            side.push(point);
        }
        side.pop();
        side
    };
    let mut all = half(&mut points.iter().copied());
    all.extend(half(&mut points.iter().rev().copied()));
    all
}

fn footprint(solid: &Solid, color: Color) -> Footprint {
    let Vec3 { x, y, z } = solid.half;
    let corners = match solid.shape {
        // The ends of a standing one, or of one that lies on its side.
        Shape::Cylinder | Shape::Sphere => (0..ROUND * 2)
            .map(|step| {
                let (sin, cos) = (step as f32 / ROUND as f32 * std::f32::consts::TAU).sin_cos();
                let up = if step < ROUND { -y } else { y };
                let up = if solid.shape == Shape::Sphere {
                    0.0
                } else {
                    up
                };
                Vec3::new(sin * x, up, cos * z)
            })
            .collect(),
        _ => [-1.0, 1.0]
            .into_iter()
            .flat_map(|a| [-1.0, 1.0].map(|b| [a, b]))
            .flat_map(|[a, b]| [-1.0, 1.0].map(|c| Vec3::new(x * a, y * b, z * c)))
            .collect::<Vec<_>>(),
    };
    let points = corners.into_iter().map(|at| solid.at + solid.turn * at);
    let up = solid.reach().y;
    Footprint {
        outline: around(points.map(|at| Vec2::new(at.x, at.z)).collect()),
        ends: [solid.at.y - up, solid.at.y + up],
        color,
    }
}

impl Play {
    /// Everything solid within `far` of `middle` as it is from above, with what is lower
    /// first. People and loose things aren't in it.
    pub fn plan(&self, middle: Vec3, far: f32) -> Vec<Footprint> {
        let near = |solid: &Solid| {
            let reach = solid.reach();
            let to = solid.at - middle;
            to.x.abs() - reach.x <= far && to.z.abs() - reach.z <= far
        };
        let solids = self.presentation_solids();
        let solids = solids.iter().filter(|solid| near(solid));
        let objects = self.stage.by_id();
        let print = |solid: &Solid| {
            let object = objects.get(&solid.id);
            footprint(solid, object.map_or(Color::WHITE, |object| object.color))
        };
        let mut all: Vec<Footprint> = solids.map(print).collect();
        all.sort_by(|a, b| a.ends[1].total_cmp(&b.ends[1]));
        all
    }

    /// The enemy in the very middle of the picture, when nothing solid is in front of them and
    /// they aren't further than `far` from the camera: who a shot would hit.
    pub fn aimed_at(&self, far: f32) -> Option<ObjectId> {
        let eye = self.camera.eye();
        let way = (self.camera.target - eye).normalize_or_zero();
        if way == Vec3::ZERO {
            return None;
        }
        let along = |who: &ObjectId| {
            let (feet, tall) = (self.feet_of(*who)?, self.tall_of(*who)?);
            // As wide as someone with their arms at their sides.
            let wide = tall * 0.17;
            let (low, high) = (feet + Vec3::Y * wide, feet + Vec3::Y * (tall - wide));
            let far = nearest(eye, way, low, high, wide)?;
            Some((*who, far))
        };
        let enemies = self.enemies();
        let all = enemies.iter().filter_map(along);
        let (who, met) = all.min_by(|a, b| a.1.total_cmp(&b.1))?;
        let solids = self.presentation_solids();
        let is_seen = met <= far && has_line_of_sight(&solids, eye, eye + way * met);
        is_seen.then_some(who)
    }

    /// Have something in the [`news`](Self::news): `kind` is a word of your own, such as
    /// "found", which a HUD can have a sign for.
    pub fn add_news(&mut self, kind: impl Into<String>, words: impl Into<String>) {
        let at = self.score().seconds;
        self.told.news.push(NewsItem {
            kind: kind.into(),
            words: words.into(),
            at,
        });
        let extra = self.told.news.len().saturating_sub(NEWS);
        self.told.news.drain(..extra);
    }

    /// The last things from [`add_news`](Self::add_news), with the oldest first.
    pub fn news(&self) -> &[NewsItem] {
        &self.told.news
    }

    /// Whether [`set_reduced_motion`](Self::set_reduced_motion) is on.
    pub fn is_reduced_motion(&self) -> bool {
        self.reduced_motion
    }
}

/// How far a ray goes until it is within `wide` of the line between two points.
fn nearest(eye: Vec3, way: Vec3, low: Vec3, high: Vec3, wide: f32) -> Option<f32> {
    let line = high - low;
    let from = eye - low;
    let (b, c) = (way.dot(line), line.length_squared().max(1e-6));
    let (d, e) = (way.dot(from), line.dot(from));
    let below = (c - b * b).max(1e-6);
    let up = ((e - b * d) / below).clamp(0.0, 1.0);
    let place = low + line * up;
    let far = way.dot(place - eye);
    let gap = (eye + way * far).distance(place);
    (far > 0.0 && gap <= wide).then(|| (far - (wide * wide - gap * gap).sqrt()).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    fn play(objects: impl IntoIterator<Item = Object>) -> Play {
        let mut project = Project::default();
        for object in objects {
            project.add(object).unwrap();
        }
        Play::new(project.document(), None, 0.0).unwrap()
    }

    fn cube(name: &str, role: Role, at: Vec3, size: Vec3) -> Object {
        let mut object = Object::cube(name, Color::WHITE).at(at);
        object.scale = crate::Track::new(size);
        object.role = role;
        object
    }

    #[test]
    fn a_plan_has_what_is_near_from_above() {
        let hero = cube("Hero", Role::Hero, Vec3::Y * 0.5, Vec3::ONE);
        let at = Vec3::new(4.0, 1.0, 2.0);
        let wall = cube("Wall", Role::Solid, at, Vec3::new(6.0, 2.0, 1.0));
        let away = cube("Away", Role::Solid, Vec3::X * 90.0, Vec3::ONE);
        let play = play([hero, wall, away]);
        let plan = play.plan(Vec3::ZERO, 10.0);
        let [wall] = &plan[..] else {
            panic!("only the wall is there: {plan:?}");
        };
        assert_eq!(wall.outline.len(), 4);
        for corner in &wall.outline {
            let from = (*corner - Vec2::new(4.0, 2.0)).abs();
            assert!(from.distance(Vec2::new(3.0, 0.5)) < 1e-3, "{corner}");
        }
        assert!((wall.ends[0]).abs() < 1e-3 && (wall.ends[1] - 2.0).abs() < 1e-3);
    }

    #[test]
    fn who_is_in_the_middle_is_aimed_at_unless_something_is_in_front() {
        let hero = || cube("Hero", Role::Hero, Vec3::Y * 0.5, Vec3::ONE);
        let enemy = || {
            cube(
                "Foe",
                Role::Enemy,
                Vec3::new(0.0, 1.0, 9.0),
                Vec3::splat(2.0),
            )
        };
        let wall = cube(
            "Wall",
            Role::Solid,
            Vec3::new(0.0, 2.0, 5.0),
            Vec3::new(4.0, 4.0, 0.5),
        );
        let mut open = play([hero(), enemy()]);
        open.set_perspective(PerspectivePreset::first_person());
        let straight = |play: &mut Play| play.look(0.0, -play.camera().pitch);
        straight(&mut open);
        assert_eq!(open.aimed_at(50.0), Some(open.enemies()[0]));
        assert_eq!(open.aimed_at(3.0), None);
        let mut closed = play([hero(), enemy(), wall]);
        closed.set_perspective(PerspectivePreset::first_person());
        straight(&mut closed);
        assert_eq!(closed.aimed_at(50.0), None);
        open.look(1.2, 0.0);
        assert_eq!(open.aimed_at(50.0), None);
    }

    #[test]
    fn the_first_person_goes_along_without_looking_around() {
        let mut play = play([cube("Hero", Role::Hero, Vec3::Y * 0.5, Vec3::ONE)]);
        play.set_perspective(PerspectivePreset::first_person());
        let controls = Controls {
            go: Vec2::Y,
            ..Controls::default()
        };
        for _ in 0..60 {
            play.step(Duration::from_millis(16), controls);
        }
        let feet = play.feet();
        let eye = play.camera().eye();
        assert!(feet.z > 0.6);
        assert!(
            eye.with_y(0.0).distance(feet.with_y(0.0)) < 0.1,
            "{eye} {feet}"
        );
    }

    #[test]
    fn news_are_kept_until_there_are_many() {
        let mut play = play([cube("Hero", Role::Hero, Vec3::Y * 0.5, Vec3::ONE)]);
        for n in 0..40 {
            play.add_news("found", format!("Fish {n}"));
        }
        assert_eq!(play.news().len(), NEWS);
        assert_eq!(play.news().last().unwrap().words, "Fish 39");
    }
}
