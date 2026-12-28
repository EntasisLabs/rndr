//! Moving between outside, inside and close to one point, and back the same
//! way. Everything here is a pure function of a few numbers and the clock,
//! so any move can turn around halfway.

use crate::camera::Camera;
use crate::curve::{mix, mix3, smooth, V3};
use crate::frame::Shot;
use crate::scene::{Id, Scene};
use std::f32::consts::{PI, TAU};

/// Wheel points that carry the camera all the way from outside to inside.
const WHEEL_SPAN: f32 = 360.0;
/// How quickly a move closes on its goal: a spring of this many radians a
/// second, damped so it never overshoots. Most of a move takes half a second.
const PACE: f32 = 9.0;
/// Radians a second the scene sways through.
const SWAY: f32 = 0.42;
/// Furthest a person can tilt the camera from level.
const MAX_TILT: f32 = 1.2;

/// The two cameras a view travels between, and how it behaves there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Route {
    /// Where it starts and backs out to.
    pub outside: Camera,
    /// Where scrolling in leads.
    pub inside: Camera,
    /// How close to a point it flies when one is chosen, in world units.
    pub close: f32,
    /// How far along, 0 to 1, points can be chosen. 0 is from the start.
    pub open_at: f32,
    /// How much of a person's turning survives inside, 0 to 1. At 0 the
    /// camera settles to the authored view on the way in.
    pub turn_inside: f32,
}

impl Route {
    /// From outside a [`crate::Shell`] to an authored view inside it. Points
    /// can be chosen once inside, where the camera settles to `inside`'s own
    /// angle so labels have the room they were given.
    pub fn through(outside: Camera, inside: Camera) -> Self {
        Self {
            outside,
            inside,
            close: 0.365,
            open_at: 0.92,
            turn_inside: 0.0,
        }
    }

    /// An open scene with nothing to pass through. Points can be chosen
    /// straight away, scrolling moves in to a bit over half the distance and
    /// turning works throughout.
    pub fn open(camera: Camera) -> Self {
        let distance = camera.distance;
        Self {
            outside: camera,
            inside: camera.close_to(camera.target, distance * 0.55),
            close: distance * 0.4,
            open_at: 0.0,
            turn_inside: 1.0,
        }
    }

    /// A route that suits `scene`: through its shell, or open around its
    /// points.
    pub fn suiting(scene: &Scene) -> Self {
        let (center, radius) = scene.bounds().unwrap_or(([0.0; 3], 1.0));
        let outside = Camera::framing(center, radius);
        if scene.shell.is_some() {
            Self::through(outside, Camera::new(center, radius * 0.54))
        } else {
            Self::open(outside)
        }
    }

    /// How close to a chosen point it flies.
    pub fn close(mut self, distance: f32) -> Self {
        self.close = distance;
        self
    }
}

/// Which of the three places a view is at, or on its way to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Level {
    /// The far end of the route.
    Outside,
    /// Among the points.
    Inside,
    /// Close to this one.
    Focused(Id),
}

/// A number on its way to a goal, starting and stopping gently and turning
/// around without a jolt.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Eased {
    value: f32,
    speed: f32,
}

impl Eased {
    fn at(value: f32) -> Self {
        Self { value, speed: 0.0 }
    }

    /// Steps `dt` seconds toward `goal`, exactly, so the path is the same at
    /// any frame rate. Lands on the goal once it is near and slow, or at once
    /// when motion is `reduced`.
    fn step(&mut self, goal: f32, dt: f32, reduced: bool) {
        let gap = self.value - goal;
        let pull = self.speed + PACE * gap;
        let fall = (-PACE * dt).exp();
        self.value = goal + (gap + pull * dt) * fall;
        self.speed = (self.speed - PACE * pull * dt) * fall;
        if reduced || (self.value - goal).abs() < 0.0005 && self.speed.abs() < 0.02 {
            *self = Self::at(goal);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Focus {
    id: Id,
    at: V3,
    /// How far the camera has closed in, 0 to 1.
    amount: Eased,
    leaving: bool,
    /// The point it is crossing over from, and how far across it is.
    from: Option<(Id, V3)>,
    across: Eased,
}

/// Where a view is along its [`Route`] and where it is going.
///
/// A [`crate::SpaceView`] owns one and feeds it input. It also works alone:
/// call [`tick`](Self::tick) each frame and take a [`shot`](Self::shot).
#[derive(Clone, Debug, PartialEq)]
pub struct Travel {
    route: Route,
    depth: Eased,
    goal: f32,
    turned: [f32; 2],
    focus: Option<Focus>,
    phase: f32,
    paused: bool,
}

impl Travel {
    /// At the outside end of `route`, at rest.
    pub fn new(route: Route) -> Self {
        Self {
            route,
            depth: Eased::at(0.0),
            goal: 0.0,
            turned: [0.0; 2],
            focus: None,
            phase: 0.0,
            paused: false,
        }
    }

    /// The route it follows.
    pub fn route(&self) -> &Route {
        &self.route
    }

    /// How far along the route it is, 0 outside to 1 inside.
    pub fn depth(&self) -> f32 {
        self.depth.value
    }

    /// Where it is going, or where it is once settled.
    pub fn level(&self) -> Level {
        match &self.focus {
            Some(focus) if !focus.leaving => Level::Focused(focus.id.clone()),
            _ if self.goal > 0.0 && self.goal >= self.route.open_at => Level::Inside,
            _ => Level::Outside,
        }
    }

    /// The point it is close to, closing in on, or still backing away from,
    /// and how close it is, 0 to 1.
    pub fn focus(&self) -> Option<(&Id, f32)> {
        self.focus.as_ref().map(|f| (&f.id, f.amount.value))
    }

    /// Far enough along that points can be chosen, and not close to one.
    pub fn is_open(&self) -> bool {
        self.depth.value >= self.route.open_at && self.focus.is_none()
    }

    /// Heads inside.
    pub fn enter(&mut self) {
        self.goal = 1.0;
    }

    /// Heads one level back: from a point to the strands, from the strands
    /// to outside. `false` when it is already outside or on its way.
    pub fn back(&mut self) -> bool {
        match &mut self.focus {
            Some(focus) if !focus.leaving => {
                focus.leaving = true;
                true
            }
            _ => std::mem::replace(&mut self.goal, 0.0) > 0.0,
        }
    }

    /// Flies to the point `id` at world position `at`, from wherever it is.
    /// From one point to another it crosses over without backing out.
    pub fn fly_to(&mut self, id: impl Into<Id>, at: [f32; 3]) {
        let id = id.into();
        if self.goal < self.route.open_at {
            self.goal = 1.0;
        }
        let (amount, from) = match self.focus.take() {
            Some(old) if old.id == id && old.at == at => {
                self.focus = Some(Focus {
                    leaving: false,
                    ..old
                });
                return;
            }
            Some(old) if old.amount.value > 0.0 => {
                let aim = old.aim();
                (old.amount, Some((old.id, aim)))
            }
            _ => (Eased::at(0.0), None),
        };
        self.focus = Some(Focus {
            id,
            at,
            amount,
            leaving: false,
            across: Eased::at(if from.is_some() { 0.0 } else { 1.0 }),
            from,
        });
    }

    /// Moves along the route by wheel points; positive goes in. Close to a
    /// point, going out backs away from it and going in does nothing.
    pub fn wheel(&mut self, points: f32) {
        if !points.is_finite() || points == 0.0 {
            return;
        }
        if let Some(focus) = &mut self.focus {
            focus.leaving |= points < 0.0;
            return;
        }
        self.goal = (self.goal + points / WHEEL_SPAN).clamp(0.0, 1.0);
    }

    /// Turns the scene by radians, where the route allows it.
    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        if !yaw.is_finite() || !pitch.is_finite() || self.turning() <= 0.0 || self.focus.is_some() {
            return;
        }
        self.turned[0] += yaw;
        self.turned[1] = (self.turned[1] + pitch).clamp(-MAX_TILT, MAX_TILT);
    }

    /// Stops or resumes the gentle sway. Moves still finish.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// The sway is stopped.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Steps `dt` seconds on. With `reduced` motion nothing sways and moves
    /// jump to their end.
    pub fn tick(&mut self, dt: f32, reduced: bool) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.05)
        } else {
            0.0
        };
        if !reduced && !self.paused {
            self.phase = (self.phase + dt * SWAY) % TAU;
        }
        self.depth.step(self.goal, dt, reduced);
        if self.turning() >= 1.0 {
            // The same view, without the whole turns a person has spun it
            // through, which the camera would otherwise unwind on the way in.
            self.turned[0] = (self.turned[0] + PI).rem_euclid(TAU) - PI;
        }
        if let Some(focus) = &mut self.focus {
            focus.across.step(1.0, dt, reduced);
            if focus.across.value == 1.0 {
                focus.from = None;
            }
            let goal = if focus.leaving { 0.0 } else { 1.0 };
            focus.amount.step(goal, dt, reduced);
            if focus.leaving && focus.amount.value == 0.0 {
                self.focus = None;
            }
        }
    }

    /// The camera is moving, apart from any sway.
    pub fn moving(&self) -> bool {
        self.depth.value != self.goal
            || self
                .focus
                .as_ref()
                .is_some_and(|f| f.leaving || f.amount.value != 1.0 || f.across.value != 1.0)
    }

    /// How much of the person's turning applies here.
    fn turning(&self) -> f32 {
        mix(
            1.0 - smooth(0.12, 0.96, self.depth.value),
            1.0,
            self.route.turn_inside,
        )
    }

    /// The camera now.
    pub fn camera(&self) -> Camera {
        let w = self.turning();
        let along = Camera::between(&self.route.outside, &self.route.inside, self.depth.value)
            .turned(self.turned[0] * w, self.turned[1] * w);
        match &self.focus {
            Some(focus) => {
                let near = along.close_to(focus.aim(), self.route.close);
                Camera::between(&along, &near, focus.amount.value)
            }
            None => along,
        }
    }

    /// What to take a [`crate::Frame`] of.
    pub fn shot(&self) -> Shot {
        let mut focus = Vec::new();
        if let Some(f) = &self.focus {
            let across = if f.from.is_some() {
                f.across.value
            } else {
                1.0
            };
            focus.push((f.id.clone(), f.amount.value * across));
            if let Some((from, _)) = &f.from {
                focus.push((from.clone(), f.amount.value * (1.0 - across)));
            }
        }
        Shot {
            camera: self.camera(),
            phase: self.phase,
            reveal: if self.route.open_at > 0.0 {
                self.depth.value
            } else {
                1.0
            },
            focus,
            lit: None,
        }
    }

    /// Follows a changed scene: a point that moved is followed, one that
    /// left is let go of without flying to anything else.
    pub(crate) fn rescene(&mut self, scene: &Scene) {
        let Some(focus) = &mut self.focus else {
            return;
        };
        match scene.position(&focus.id) {
            Some(at) if at == focus.at => {}
            Some(at) => {
                let leaving = focus.leaving;
                let id = focus.id.clone();
                self.fly_to(id, at);
                if let Some(focus) = &mut self.focus {
                    focus.leaving = leaving;
                }
            }
            // Its amount eases away from where it was; the id lights nothing.
            None => focus.leaving = true,
        }
    }
}

impl Focus {
    /// Where the camera looks: the point, or on the way over to it.
    fn aim(&self) -> V3 {
        match &self.from {
            Some((_, from)) => mix3(*from, self.at, self.across.value),
            None => self.at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn travel() -> Travel {
        Travel::new(Route::through(
            Camera::new([0.0; 3], 3.67),
            Camera::new([0.0; 3], 0.54),
        ))
    }

    fn settle(t: &mut Travel) {
        for _ in 0..200 {
            t.tick(0.016, false);
        }
        assert!(!t.moving());
    }

    #[test]
    fn distance_is_even_on_a_log_scale_and_comes_back_the_same_way() {
        let mut t = travel();
        t.wheel(180.0);
        settle(&mut t);
        assert_eq!(t.depth(), 0.5);
        assert!((t.camera().distance - (3.67f32 * 0.54).sqrt()).abs() < 1e-4);
        t.enter();
        settle(&mut t);
        assert_eq!(t.camera(), t.route().inside);
        t.wheel(-180.0);
        settle(&mut t);
        assert!((t.camera().distance - (3.67f32 * 0.54).sqrt()).abs() < 1e-4);
        assert!(t.back());
        settle(&mut t);
        assert_eq!(t.camera(), t.route().outside);
        assert!(!t.back(), "nowhere further out");
    }

    #[test]
    fn a_flight_turns_around_without_a_jump() {
        let mut t = travel();
        t.fly_to("a", [0.2, 0.1, 0.0]);
        let mut last = t.camera().eye();
        for step in 0..400 {
            match step {
                30 => assert!(t.back()),
                36 => t.fly_to("a", [0.2, 0.1, 0.0]),
                80 => t.fly_to("b", [-0.3, 0.0, 0.1]),
                90 => t.fly_to("a", [0.2, 0.1, 0.0]),
                160 => assert!(t.back()),
                170 => assert!(t.back(), "and straight on out"),
                _ => {}
            }
            t.tick(0.016, false);
            let eye = t.camera().eye();
            let step_len = (0..3)
                .map(|n| (eye[n] - last[n]).powi(2))
                .sum::<f32>()
                .sqrt();
            // Against how far away it is: 15 centimetres is a jump up close.
            assert!(
                step_len < 0.2 * t.camera().distance,
                "jumped {step_len} at {step}"
            );
            last = eye;
        }
        assert_eq!(t.level(), Level::Outside);
        assert_eq!(t.camera(), t.route().outside);
    }

    #[test]
    fn whole_turns_are_not_unwound_on_the_way_in() {
        let mut t = travel();
        t.turn(TAU * 3.0 + 0.4, 0.0);
        t.tick(0.016, false);
        assert!((t.camera().yaw - 0.4).abs() < 1e-3);
        t.turn(f32::NAN, 0.0);
        t.turn(0.0, 9.0);
        assert!(t.camera().pitch <= MAX_TILT);
        t.enter();
        settle(&mut t);
        assert_eq!(t.camera().yaw, 0.0, "settled to the authored view");
    }

    #[test]
    fn reduced_motion_jumps_and_never_sways() {
        let mut t = travel();
        t.wheel(90.0);
        t.tick(0.016, true);
        assert_eq!(t.depth(), 0.25);
        t.fly_to("a", [0.0; 3]);
        t.tick(0.016, true);
        assert_eq!(t.focus().unwrap().1, 1.0);
        assert!(!t.moving());
        assert!(t.back());
        t.tick(0.016, true);
        assert_eq!(t.level(), Level::Inside);
        assert_eq!(t.shot().phase, 0.0);
    }

    #[test]
    fn an_open_route_can_be_chosen_from_at_once_and_stays_where_it_was() {
        let mut t = Travel::new(Route::open(Camera::new([0.0; 3], 4.0)));
        assert!(t.is_open());
        t.fly_to("a", [1.0, 0.0, 0.0]);
        settle(&mut t);
        assert!(t.back());
        settle(&mut t);
        assert_eq!(t.camera(), t.route().outside);
        assert_eq!(t.shot().reveal, 1.0);
    }
}
