//! What falls, tumbles and gets pushed around, by the Rapier library.

use std::collections::BTreeMap;

use rapier3d::math::{Pose as Spot, Rotation, Vector};
use rapier3d::prelude::{
    ColliderBuilder, ColliderHandle, PhysicsWorld, RigidBody, RigidBodyBuilder, RigidBodyHandle,
    RigidBodyType, SharedShape,
};

use super::*;
use crate::form::Make;

mod limp;
#[cfg(test)]
mod tests;

/// What loose things fall faster by each second, in the player's heights. That is
/// as it really is for a person. The player falls faster, as they do in games.
const FALLS: f32 = 5.5;
/// How much stronger the player is than something loose of the same size.
const STRONG: f32 = 5.0;
/// When it hits something faster than this, in heights a second, that goes faster
/// than it by this much, and this much of that is up.
const KICKS: f32 = 0.5;
const KICK: f32 = 1.5;
const LIFT: f32 = 0.2;
/// Things slide less the more this is.
const GRIP: f32 = 0.6;
/// How much of its speed a ball keeps when it bounces, and anything else.
const BOUNCE: f32 = 0.45;
const THUD: f32 = 0.1;
/// In heights a second: what the timeline moves faster than this is somewhere else
/// at once, and pushes nothing on the way.
const JUMPY: f32 = 12.0;
/// The same when the timeline starts over, which small steps can do as well.
const RESTARTS: f32 = 2.0;
/// Nothing falls or flies faster, in heights a second.
const FASTEST: f32 = 25.0;
/// How far the floor goes each way, in heights. Rapier is less exact about a
/// larger one, and an endless one lets some shapes sink in. Past that is another.
const FLOOR: f32 = 100.0;
const FAR_FLOOR: f32 = 5000.0;
/// How many flat sides a shape has that is round, but wider one way than another.
const SIDES_AROUND: usize = 20;

/// What changes its speed by this much at once has hit something, in heights a second,
/// and by this much that is as hard as it gets.
const BUMP: f32 = 0.7;
const HARD: f32 = 4.0;
/// How many steps what has hit something isn't heard again.
const QUIET: u32 = 14;

/// The first hero, who is as strong as all others.
const PLAYER: usize = 0;

/// Everything loose in a scene, and what stops it. There is none without anything
/// loose, since it would cost time for nothing.
pub struct Bodies {
    world: PhysicsWorld,
    loose: Vec<Loose>,
    /// By object, which of `loose` it goes with.
    goes: HashMap<ObjectId, usize>,
    /// What isn't loose.
    firm: BTreeMap<ObjectId, Firm>,
    /// The heroes, and then the enemies.
    walkers: Vec<Walker>,
    /// The shapes of everything loose now.
    solids: Vec<Solid>,
    /// How tall the player is.
    tall: f32,
    /// Where something hit something since this was last emptied, and how hard.
    pub bumps: Vec<(Vec3, f32)>,
    /// By body, how many more steps it is quiet.
    quiet: HashMap<RigidBodyHandle, u32>,
}

/// Someone who walks by themselves, and only stops things, until they go limp.
struct Walker {
    /// What stops things.
    body: RigidBodyHandle,
    tall: f32,
    /// How much it weighs against what it pushes.
    weight: f32,
    limp: Option<limp::Limp>,
}

/// A loose object with everything on it.
struct Loose {
    id: ObjectId,
    body: RigidBodyHandle,
    /// Where it is, and where it was a step before.
    now: Place,
    was: Place,
    /// Its shapes, from where it is.
    parts: Vec<Solid>,
}

/// Something that only the timeline moves.
struct Firm {
    body: RigidBodyHandle,
    collider: ColliderHandle,
    solid: Solid,
    moves: bool,
    seen: bool,
}

fn vector(v: Vec3) -> Vector {
    Vector::from_array(v.to_array())
}

fn vec3(v: Vector) -> Vec3 {
    Vec3::from_array(v.to_array())
}

fn spot(at: Vec3, turn: Quat) -> Spot {
    Spot::from_parts(vector(at), Rotation::from_array(turn.to_array()))
}

fn place(spot: &Spot) -> Place {
    Place {
        at: vec3(spot.translation),
        turn: Quat::from_array(spot.rotation.to_array()).normalize(),
    }
}

impl Place {
    /// What is at `other` in the scene, from here.
    pub fn to(self, other: Self) -> Self {
        let back = self.turn.inverse();
        Self {
            at: back * (other.at - self.at),
            turn: (back * other.turn).normalize(),
        }
    }

    pub fn mix(self, to: Self, along: f32) -> Self {
        Self {
            at: self.at.lerp(to.at, along),
            turn: self.turn.slerp(to.turn, along),
        }
    }
}

/// A shape for Rapier. `least` is how thick it is at least. One that `tumbles` can be
/// simpler.
fn shape(solid: &Solid, least: f32, tumbles: bool) -> SharedShape {
    let half = solid.half.max(Vec3::splat(least));
    // One that is wider one way than another is made of flat sides.
    let ring = |y: f32, wide: f32| {
        (0..SIDES_AROUND).map(move |side| {
            let around = side as f32 / SIDES_AROUND as f32 * std::f32::consts::TAU;
            vector(half * Vec3::new(around.sin() * wide, y, around.cos() * wide))
        })
    };
    let hull = |points: Vec<Vector>| SharedShape::convex_hull(&points);
    let made = |form: &Form| {
        let pieces = if tumbles {
            form.blocks()
        } else {
            form.hulls().iter().map(|h| h.points.clone()).collect()
        };
        let pieces = pieces.iter().filter_map(|points| {
            let points = points.iter().map(|at| vector(half * 2.0 * *at));
            let piece = hull(points.collect())?;
            Some((Spot::IDENTITY, piece))
        });
        let mut pieces: Vec<_> = pieces.collect();
        match pieces.len() {
            0 => None,
            1 => pieces.pop().map(|(_, piece)| piece),
            _ => Some(SharedShape::compound(pieces)),
        }
    };
    let round = match &solid.shape {
        Shape::Made(form) => made(form),
        Shape::Sphere if solid.is_even() => Some(SharedShape::ball(half.x)),
        Shape::Sphere => {
            const RINGS: usize = 10;
            let rings = (0..=RINGS).flat_map(|at| {
                let (wide, y) = (at as f32 / RINGS as f32 * std::f32::consts::PI).sin_cos();
                let ends = at == 0 || at == RINGS;
                ring(y, wide).take(if ends { 1 } else { SIDES_AROUND })
            });
            hull(rings.collect())
        }
        Shape::Cylinder if solid.is_even() => Some(SharedShape::cylinder(half.y, half.x)),
        Shape::Cylinder => hull(ring(-1.0, 1.0).chain(ring(1.0, 1.0)).collect()),
        Shape::Cube | Shape::Plane | Shape::Bone => None,
    };
    round.unwrap_or_else(|| SharedShape::cuboid(half.x, half.y, half.z))
}

fn collider(solid: &Solid, least: f32, tumbles: bool) -> ColliderBuilder {
    let bounce = if solid.shape == Shape::Sphere {
        BOUNCE
    } else {
        THUD
    };
    ColliderBuilder::new(shape(solid, least, tumbles))
        .friction(GRIP)
        .restitution(bounce)
}

impl Document {
    /// What `id` tumbles with: the last thing up its chain that is loose. `None`
    /// when it isn't loose, or only a limb of a character is.
    fn tumbles_with(&self, id: ObjectId) -> Option<ObjectId> {
        let loose = |object: &&Object| self.role(object.id) == Role::Loose;
        let last = self.chain(Some(id)).filter(loose).last()?;
        let mut characters = self.characters.iter();
        let whole = |c: &Character| c.bones.first() == Some(&last.id);
        (last.shape != Shape::Bone || characters.any(whole)).then_some(last.id)
    }
}

impl Walker {
    fn new(world: &mut PhysicsWorld, [tall, wide]: [f32; 2]) -> Self {
        // It only stops things. Pushing them is up to `shove`, which gets tired.
        // What it stands on doesn't touch it, or that couldn't tip over.
        let low = (wide + tall * 0.1).min(tall * 0.5);
        let high = (tall - wide).max(low);
        let (body, _) = world.insert(
            RigidBodyBuilder::kinematic_position_based(),
            ColliderBuilder::capsule_from_endpoints(Vector::Y * low, Vector::Y * high, wide * 0.9)
                .friction(0.0)
                .friction_combine_rule(rapier3d::prelude::CoefficientCombineRule::Multiply),
        );
        Self {
            body,
            tall,
            weight: STRONG * std::f32::consts::PI * wide * wide * (tall - wide * 0.7),
            limp: None,
        }
    }
}

impl Bodies {
    /// Whether anything in a scene is loose, but for the player.
    pub fn are_in(stage: &Document, own: &HashSet<ObjectId>) -> bool {
        let mut others = stage.objects.iter().filter(|o| !own.contains(&o.id));
        others.any(|o| o.role == Role::Loose)
    }

    /// Take over what is loose in `stage`, from where it is on `frame`. `own` is
    /// all that is a part of the walkers. Those are as tall and half as wide as
    /// `sizes` says, with the player first.
    pub fn new(
        stage: &mut Document,
        own: &HashSet<ObjectId>,
        frame: f32,
        sizes: &[[f32; 2]],
    ) -> Self {
        let tall = sizes[PLAYER][0];
        let mut world = PhysicsWorld::new();
        world.gravity = vector(Vec3::NEG_Y * FALLS * tall);
        let steps = &mut world.integration_parameters;
        steps.dt = STEP;
        steps.length_unit = tall;
        steps.normalized_max_linear_velocity = FASTEST;
        // What starts inside something is let out slowly.
        steps.normalized_max_corrective_velocity = 1.5;
        let walkers = sizes.iter().map(|size| Walker::new(&mut world, *size));
        let walkers = walkers.collect();
        let mut bodies = Self {
            world,
            loose: Vec::new(),
            goes: HashMap::new(),
            firm: BTreeMap::new(),
            walkers,
            solids: Vec::new(),
            tall,
            bumps: Vec::new(),
            quiet: HashMap::new(),
        };
        bodies.take(stage, own, frame);
        bodies
    }

    /// Have one more walker, who is as tall and half as wide as `size` says.
    pub fn join(&mut self, size: [f32; 2]) {
        self.walkers.push(Walker::new(&mut self.world, size));
    }

    /// Have what is loose with one of these be gone.
    pub fn forget(&mut self, ids: &HashSet<ObjectId>) {
        for loose in &mut self.loose {
            if ids.contains(&loose.id) {
                self.world.remove_body_with_colliders(loose.body, true);
                loose.parts.clear();
            }
        }
        self.goes.retain(|id, _| !ids.contains(id));
        self.look();
    }

    /// Take over what is loose in `stage` and wasn't yet.
    pub fn take(&mut self, stage: &mut Document, own: &HashSet<ObjectId>, frame: f32) {
        let before = self.loose.len();
        let places = stage.places(frame);
        let others = stage.objects.iter().filter(|o| !own.contains(&o.id));
        let others = others.filter(|o| !self.goes.contains_key(&o.id));
        let pairs = others.filter_map(|o| Some((o.id, stage.tumbles_with(o.id)?)));
        let pairs: Vec<(ObjectId, ObjectId)> = pairs.collect();
        for (id, first) in &pairs {
            if id == first {
                self.goes.insert(*id, self.loose.len());
                self.loose.push(Loose {
                    id: *id,
                    body: RigidBodyHandle::invalid(),
                    now: places[id],
                    was: places[id],
                    parts: Vec::new(),
                });
            }
        }
        for (id, first) in &pairs {
            self.goes.insert(*id, self.goes[first]);
        }
        let solids = everything(stage, own, frame, &places);
        let mut firm = Vec::new();
        for solid in solids.filter(|solid| stage.role(solid.id).is_solid()) {
            let new = self.goes.get(&solid.id).filter(|at| **at >= before);
            if let Some(at) = new {
                let loose = &mut self.loose[*at];
                let from = loose.now.to(solid.place());
                loose.parts.push(solid.put(from));
            } else {
                firm.push(solid);
            }
        }
        // What is in the middle of something would be stuck there, and starts on
        // top of that.
        for loose in &mut self.loose[before..] {
            let is_in =
                |at: Vec3| at.y < 0.0 || firm.iter().any(|f| f.nearest(at).distance(at) < 1e-3);
            let is_stuck = |loose: &Loose| {
                let mut parts = loose.parts.iter();
                parts.any(|part| is_in(loose.now.on(part.at, part.turn).at))
            };
            let mut tries = 0..1000;
            while is_stuck(loose) && tries.next().is_some() {
                loose.now.at.y += self.tall * 0.05;
            }
            loose.was = loose.now;
            let parts = loose.parts.iter();
            firm.extend(parts.map(|part| part.clone().put(loose.now.on(part.at, part.turn))));
        }
        // All of it stays as it is now.
        for (id, first) in &pairs {
            let Ok(object) = stage.find(*id) else {
                continue;
            };
            if id == first {
                object.parent = None;
            }
            let on = object.parent.map_or(Place::SCENE, |on| places[&on]);
            let from = on.to(places[id]);
            object.planted = None;
            object.position = Track::new(from.at);
            object.rotation = Track::new(degrees_near(from.turn, Vec3::ZERO));
            object.scale = Track::new(object.scale.at(frame));
        }
        if before == 0 {
            self.lay_floor();
        }
        let least = self.tall * 0.005;
        for loose in &mut self.loose[before..] {
            // What isn't quite round would rock on its flat sides for long.
            let rocks = |part: &Solid| match &part.shape {
                Shape::Sphere => !part.is_even(),
                Shape::Made(form) => form
                    .sketch()
                    .is_some_and(|sketch| sketch.make == Make::Spun),
                _ => false,
            };
            let damping = if loose.parts.iter().any(rocks) {
                3.0
            } else {
                0.4
            };
            let body = RigidBodyBuilder::dynamic()
                .pose(spot(loose.now.at, loose.now.turn))
                .angular_damping(damping)
                .linear_damping(0.02)
                .ccd_enabled(true);
            loose.body = self.world.insert_body(body);
            for part in &loose.parts {
                let part = collider(part, least, true).position(spot(part.at, part.turn));
                self.world.insert_collider(part, Some(loose.body));
            }
        }
        self.look();
    }

    fn lay_floor(&mut self) {
        let sum: Vec3 = self.loose.iter().map(|loose| loose.now.at).sum();
        let middle = sum / self.loose.len().max(1) as f32;
        let deep = FLOOR * 0.1;
        for (wide, low) in [(FLOOR, 0.0), (FAR_FLOOR, 0.02)] {
            let half = Vector::new(wide, deep, wide) * self.tall;
            let at = middle.with_y(-(deep + low) * self.tall);
            let floor = ColliderBuilder::cuboid(half.x, half.y, half.z).friction(GRIP);
            self.world
                .insert(RigidBodyBuilder::fixed().translation(vector(at)), floor);
        }
    }

    /// Whether it moves by itself.
    pub fn has(&self, id: ObjectId) -> bool {
        self.goes.contains_key(&id)
    }

    /// What `id` moves with, when it does.
    pub fn whole(&self, id: ObjectId) -> ObjectId {
        self.goes.get(&id).map_or(id, |at| self.loose[*at].id)
    }

    /// The shapes of everything loose.
    pub fn solids(&self) -> &[Solid] {
        &self.solids
    }

    /// Move what isn't loose to where it is a step later. The timeline can have
    /// started over since the last one.
    pub fn steer(&mut self, solids: &[Solid], over: bool) {
        let least = self.tall * 0.002;
        for firm in self.firm.values_mut() {
            firm.seen = false;
        }
        for solid in solids {
            let to = spot(solid.at, solid.turn);
            let Some(firm) = self.firm.get_mut(&solid.id) else {
                let body = RigidBodyBuilder::fixed().pose(to);
                let (body, collider) = self.world.insert(body, collider(solid, least, false));
                let firm = Firm {
                    body,
                    collider,
                    solid: solid.clone(),
                    moves: false,
                    seen: true,
                };
                self.firm.insert(solid.id, firm);
                continue;
            };
            firm.seen = true;
            let was = std::mem::replace(&mut firm.solid, solid.clone());
            if was.half != solid.half {
                if let Some(collider) = self.world.colliders.get_mut(firm.collider) {
                    collider.set_shape(shape(solid, least, false));
                }
            }
            let moves = (was.at, was.turn) != (solid.at, solid.turn);
            if !moves && !firm.moves {
                continue;
            }
            let Some(body) = self.world.bodies.get_mut(firm.body) else {
                continue;
            };
            if !firm.moves {
                body.set_body_type(RigidBodyType::KinematicPositionBased, true);
            }
            firm.moves = moves;
            let far = was.at.distance(solid.at)
                + was.turn.angle_between(solid.turn) * solid.half.length();
            let most = if over { RESTARTS } else { JUMPY };
            if far > most * self.tall * STEP {
                body.set_position(to, true);
            } else {
                body.set_next_kinematic_position(to);
            }
        }
        let gone = self.firm.values().filter(|firm| !firm.seen);
        for body in gone.map(|firm| firm.body).collect::<Vec<_>>() {
            self.world.remove_body_with_colliders(body, true);
        }
        self.firm.retain(|_, firm| firm.seen);
    }

    fn body(&self, id: ObjectId) -> Option<RigidBodyHandle> {
        Some(self.loose[*self.goes.get(&id)?].body)
    }

    /// Have a punch hit something loose at `at`, which goes `way` at `speed` when it
    /// is light enough.
    pub fn punch(&mut self, id: ObjectId, at: Vec3, way: Vec3, speed: f32) {
        let weight = self.walkers[PLAYER].weight;
        let body = self.body(id).and_then(|b| self.world.bodies.get_mut(b));
        if let Some(body) = body {
            let push = speed / (1.0 / body.mass() + 1.0 / weight);
            body.apply_impulse_at_point(vector(way * push), vector(at), true);
        }
    }

    /// Have the player at `feet` run into something loose at `at`. It goes `way`,
    /// which is one unit long, at `speed`. Returns how fast it still can, which is
    /// `speed` for what isn't loose or gives way.
    pub fn shove(&mut self, id: ObjectId, at: Vec3, way: Vec3, speed: f32) -> Option<f32> {
        let weight = self.walkers[PLAYER].weight;
        let body = self.body(id)?;
        let body = self.world.bodies.get_mut(body)?;
        let gives = vec3(body.velocity_at_point(vector(at))).dot(way);
        if speed <= gives {
            return Some(speed);
        }
        let mass = body.mass();
        // Running into it sends it flying, and up a little.
        let hit = speed - gives > KICKS * self.tall && way.y == 0.0;
        let (more, way) = if hit {
            (KICK, (way + Vec3::Y * LIFT).normalize())
        } else {
            (1.0, way)
        };
        let push = more * (speed - gives) / (1.0 / mass + 1.0 / weight);
        body.apply_impulse_at_point(vector(way * push), vector(at), true);
        Some(speed - push / weight)
    }

    /// Have the player land on something loose at `speed`. One who stands there
    /// has the speed of falling for a step.
    pub fn land(&mut self, id: ObjectId, at: Vec3, speed: f32) {
        if speed > GRAVITY * self.tall * STEP * 1.5 {
            self.press(id, at, speed);
        }
    }

    /// Have what the player stands on carry it for a step. When both have been
    /// still for a while it already does, and can go to sleep.
    pub fn carry(&mut self, id: ObjectId, at: Vec3, stands: bool) {
        let body = self.body(id).and_then(|body| self.world.bodies.get(body));
        let slow = |body: &RigidBody| {
            let speed = vec3(body.velocity_at_point(vector(at))).length();
            speed < self.tall * 0.05
        };
        if !(stands && body.is_some_and(slow)) {
            self.press(id, at, FALLS * self.tall * STEP);
        }
    }

    fn press(&mut self, id: ObjectId, at: Vec3, speed: f32) {
        let weight = self.walkers[PLAYER].weight;
        let Some(body) = self.body(id).and_then(|b| self.world.bodies.get_mut(b)) else {
            return;
        };
        if !body.is_sleeping() {
            // Something light would be squeezed through the floor.
            let press = weight.min(body.mass() * 2.0) * speed;
            body.apply_impulse_at_point(vector(Vec3::NEG_Y * press), vector(at), false);
        }
    }

    /// Let a step go by, with the walkers at these places.
    pub fn step(&mut self, feet: impl IntoIterator<Item = Vec3>) {
        for (walker, feet) in self.walkers.iter().zip(feet) {
            if let Some(body) = self.world.bodies.get_mut(walker.body) {
                body.set_position(spot(feet, Quat::IDENTITY), false);
            }
        }
        self.calm_down();
        let speeds = self.speeds();
        self.world.step();
        self.listen(speeds);
        let loose = self.loose.iter_mut();
        let loose = loose.map(|loose| (loose.body, &mut loose.now, &mut loose.was));
        let limp = self.walkers.iter_mut().filter_map(|w| w.limp.as_mut());
        let limp = limp.flat_map(|limp| &mut limp.parts);
        let limp = limp.map(|part| (part.body, &mut part.now, &mut part.was));
        for (body, now, was) in loose.chain(limp) {
            *was = *now;
            let Some(body) = self.world.bodies.get_mut(body) else {
                continue;
            };
            if body.is_sleeping() {
                continue;
            }
            let to = place(body.position());
            if to.at.is_finite() && to.turn.is_finite() && to.at.length() < FARTHEST {
                *now = to;
            } else {
                body.set_position(spot(was.at, was.turn), true);
                body.set_linvel(Vector::ZERO, true);
                body.set_angvel(Vector::ZERO, true);
            }
        }
        self.look();
    }

    /// How fast everything goes that can bump into something.
    fn speeds(&self) -> Vec<(RigidBodyHandle, Vector)> {
        let loose = self.loose.iter().map(|loose| loose.body);
        // The hips say enough of someone who is limp.
        let limp = self
            .walkers
            .iter()
            .filter_map(|walker| walker.limp.as_ref());
        let limp = limp.filter_map(|limp| Some(limp.parts.first()?.body));
        let bodies = loose.chain(limp);
        let awake = bodies.filter_map(|body| Some((body, self.world.bodies.get(body)?)));
        let awake = awake.filter(|(_, body)| !body.is_sleeping());
        awake.map(|(id, body)| (id, body.linvel())).collect()
    }

    /// Notice what changed its speed at once, and so has hit something.
    fn listen(&mut self, speeds: Vec<(RigidBodyHandle, Vector)>) {
        self.quiet.retain(|_, left| {
            *left -= 1;
            *left > 0
        });
        for (id, was) in speeds {
            let Some(body) = self.world.bodies.get(id) else {
                continue;
            };
            let hit = vec3(body.linvel() - was).length() / self.tall;
            if hit > BUMP && !self.quiet.contains_key(&id) {
                self.bumps.push((vec3(body.translation()), hit / HARD));
                self.quiet.insert(id, QUIET);
            }
        }
    }

    fn look(&mut self) {
        self.solids.clear();
        let parts = self.loose.iter().flat_map(|loose| {
            let parts = loose.parts.iter();
            parts.map(|part| part.clone().put(loose.now.on(part.at, part.turn)))
        });
        self.solids.extend(parts);
    }

    /// Put the objects where they are, `along` the way from the last step but one
    /// to the last.
    pub fn show(&self, stage: &mut Document, along: f32) {
        self.show_limp(stage, along);
        for object in &mut stage.objects {
            let Some(at) = self.goes.get(&object.id) else {
                continue;
            };
            let loose = &self.loose[*at];
            if loose.id == object.id {
                let place = loose.was.mix(loose.now, along);
                object.position = Track::new(place.at);
                object.rotation = Track::new(degrees_near(place.turn, Vec3::ZERO));
            }
        }
    }
}
