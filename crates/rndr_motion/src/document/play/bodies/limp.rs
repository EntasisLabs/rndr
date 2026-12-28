//! A player or an enemy that has gone limp: a body for each of its main limbs, held together
//! by joints that only bend as far as those of a person do.

use rapier3d::prelude::{GenericJointBuilder, Group, InteractionGroups, JointAxesMask, JointAxis};

use super::*;
use crate::body::Body;

/// What is smaller than this isn't worth a shape of its own, in heights.
const SMALL: f32 = 0.04;
/// What moves nothing by itself has a box as thin as this.
const THIN: f32 = 0.012;
/// How much joints resist being turned.
const STIFF: f32 = 12.0;
/// How fast its limbs lose their turn while it falls, and once it lies there.
const LOOSE: f32 = 1.0;
const CALM: f32 = 6.0;
/// How fast something without joints turns at least when it falls over, in radians
/// a second.
const TIPS: f32 = 2.5;
/// How many radians someone who is thrown turns in the time of flying its height.
const TUMBLES: f32 = 2.2;
const TURNS: [JointAxis; 3] = [JointAxis::AngX, JointAxis::AngY, JointAxis::AngZ];

/// Someone limp.
pub(super) struct Limp {
    pub parts: Vec<Part>,
    strays: Vec<Stray>,
}

/// A limb, or all of what isn't a person.
pub(super) struct Part {
    /// The object that the rest of it is attached to.
    pub id: ObjectId,
    pub body: RigidBodyHandle,
    pub now: Place,
    pub was: Place,
    /// What it hangs from, and how what its object is attached to is turned there.
    on: Option<(usize, Quat)>,
}

/// A hand or a foot that isn't attached to its limb, as when it was made for one
/// that reaches for it.
struct Stray {
    id: ObjectId,
    /// The limb it goes with, and where it is on that.
    limb: (usize, Place),
    /// The same for what it is attached to.
    on: (usize, Place),
}

/// Two directions and what is upright on both, as a turn.
fn frame(x: Vec3, y: Vec3) -> Quat {
    let z = x.cross(y).normalize_or(x.any_orthonormal_vector());
    Quat::from_mat3(&glam::Mat3::from_cols(x, z.cross(x), z)).normalize()
}

/// Where the main joints of a person are now, and how those can turn.
struct Person<'a> {
    stage: &'a Document,
    bones: &'a [ObjectId],
    body: Body,
    places: &'a Places,
}

/// How a limb hangs on another part.
struct Joint {
    bone: usize,
    /// How it is turned when it is halfway between its limits, and now.
    middle: Quat,
    now: Quat,
    /// How far it turns about each of its axes. Those with nothing don't.
    limits: [Option<[f32; 2]>; 3],
    /// Where the limb ends, when it is a long one.
    end: Option<Vec3>,
    /// How much of the weight it has. By size, a big head on thin limbs would never
    /// come to rest.
    share: f32,
}

impl Person<'_> {
    fn at(&self, bone: usize) -> Vec3 {
        self.places[&self.bones[bone]].at
    }

    /// The upper part of an arm or a leg, and the lower one, that `on` carries.
    /// `middle` is the way that it hangs, and `about` the axis it bends about.
    fn limb(
        &self,
        bones: [Option<usize>; 3],
        middle: [Vec3; 2],
        most: [f32; 3],
        shares: [f32; 2],
    ) -> Vec<Joint> {
        let [Some(upper), Some(lower), end] = bones else {
            return Vec::new();
        };
        let (a, b) = (self.at(upper), self.at(lower));
        let along = (b - a).normalize_or(middle[0]);
        let end = end.map_or(b + (b - a), |end| self.at(end));
        let below = (end - b).normalize_or(along);
        let turn = self.places[&self.bones[lower]].turn;
        let object = self.stage.object(self.bones[lower]);
        let out = object.map_or(Vec3::ZERO, |lower| lower.way([a, b, end], turn));
        let about = out.cross(along).normalize_or(middle[1]);

        let bent = along.angle_between((below - about * below.dot(about)).normalize_or(along));
        let bent = bent.copysign(along.cross(below).dot(about));
        let first = frame(about, along);
        let hinge = Joint {
            bone: lower,
            middle: first,
            now: first * Quat::from_rotation_x(bent),
            limits: [Some([bent.min(0.05), bent.max(2.3)]), None, None],
            end: Some(end),
            share: shares[1],
        };
        let hangs = |along: Vec3, about: Vec3| frame(along, about.cross(along).normalize());
        let limits = most.map(|most| Some([-most, most]));
        let socket = Joint {
            bone: upper,
            middle: hangs(middle[0], middle[1]),
            now: hangs(along, about),
            limits,
            end: Some(b),
            share: shares[0],
        };
        vec![socket, hinge]
    }

    fn joints(&self) -> Vec<Joint> {
        let sides = &self.body.sides;
        let legs = sides.each_ref().map(|side| self.at(side.leg[0]));
        let arms = sides.each_ref().map(|side| self.at(side.arm[0]));
        let up = (arms[0] + arms[1] - legs[0] - legs[1]).normalize_or(Vec3::Y);
        // Left, up and ahead, as seen by the person.
        let sees = |pair: [Vec3; 2]| {
            let left = (pair[0] - pair[1]).normalize_or(Vec3::X);
            let ahead = left.cross(up).normalize_or(Vec3::Z);
            [left, ahead.cross(left), ahead]
        };
        let mut joints = Vec::new();
        let mut stiff = |bone: usize, most: [f32; 3], share: f32| {
            let [left, up, _] = sees(arms);
            let now = frame(left, up);
            joints.push(Joint {
                bone,
                middle: now,
                now,
                limits: most.map(|most| Some([-most, most])),
                end: None,
                share,
            });
        };
        if let Some(waist) = self.body.spine.get(self.body.spine.len() / 2) {
            stiff(*waist, [0.45, 0.3, 0.3], 0.27);
        }
        if let Some(neck) = self.body.neck.first().copied().or(self.body.head) {
            stiff(neck, [0.5, 0.6, 0.4], 0.09);
        }
        for (side, out) in sides.iter().zip([1.0, -1.0]) {
            let [left, up, ahead] = sees(legs);
            let hangs = (ahead * 0.55 - up * 0.8).normalize();
            let [thigh, shin, foot] = side.leg.map(Some);
            joints.extend(self.limb(
                [thigh, shin, foot],
                [hangs, left],
                [0.4, 0.5, 1.1],
                [0.1, 0.07],
            ));
            let [left, up, ahead] = sees(arms);
            let hangs = (left * out * 0.75 - up * 0.55 + ahead * 0.35).normalize();
            let about = hangs.cross(ahead).normalize();
            let [upper, lower] = side.arm.map(Some);
            joints.extend(self.limb(
                [upper, lower, side.hand],
                [hangs, about],
                [0.9, 1.2, 1.3],
                [0.05, 0.04],
            ));
        }
        joints
    }
}

impl Bodies {
    /// Have a walker fall limp from how it is in `stage` now, at `speed`. All of it
    /// is `own`, attached to `player`.
    pub fn collapse(
        &mut self,
        who: usize,
        stage: &Document,
        own: &HashSet<ObjectId>,
        player: ObjectId,
        frame: f32,
        speed: Vec3,
    ) {
        self.recover(who);
        let Walker { tall, weight, .. } = self.walkers[who];
        let places = stage.places(frame);
        let mut characters = stage.characters.iter();
        let character = characters.find(|c| c.bones.first() == Some(&player));
        let person = character.and_then(|character| {
            Some(Person {
                stage,
                bones: &character.bones,
                body: character.model.body()?,
                places: &places,
            })
        });
        let joints = person.as_ref().map_or(Vec::new(), Person::joints);
        let bones = character.map_or(&[][..], |character| &character.bones);
        let mut ids = vec![player];
        ids.extend(joints.iter().map(|joint| bones[joint.bone]));
        // Hands and feet, and the lower limb each belongs to.
        let ends = person.iter().flat_map(|person| {
            let sides = person.body.sides.iter();
            sides.flat_map(|side| [(side.hand, side.arm[1]), (Some(side.leg[2]), side.leg[1])])
        });
        let ends = ends.filter_map(|(end, limb)| Some((bones[end?], bones[limb])));
        let strays = ends.filter(|(end, limb)| stage.chain(Some(*end)).all(|o| o.id != *limb));
        let strays: Vec<(ObjectId, ObjectId)> = strays.collect();
        // The nearest of those up the chain.
        let part = |from: Option<ObjectId>| {
            let mut chain = stage.chain(from).map(|o| {
                let stray = strays.iter().find(|(end, _)| *end == o.id);
                stray.map_or(o.id, |(_, limb)| *limb)
            });
            let part = chain.find_map(|o| ids.iter().position(|id| *id == o));
            part.unwrap_or(0)
        };

        // What has no joints to give way is tipped over, and who is thrown up tumbles.
        let ahead = speed.with_y(0.0);
        let fast = ahead.length() / tall;
        let turns = if joints.is_empty() {
            fast.max(TIPS)
        } else if speed.y > 0.0 {
            fast * TUMBLES
        } else {
            0.0
        };
        let spin = Vec3::Y.cross(ahead.normalize_or(Vec3::Z)) * turns;
        let middle = places[&player].at;

        let mut parts: Vec<Part> = Vec::new();
        for id in &ids {
            let now = places[id];
            // The limbs don't turn by themselves yet, so they trail behind.
            let turns = if *id == player { spin } else { Vec3::ZERO };
            let body = RigidBodyBuilder::dynamic()
                .pose(spot(now.at, now.turn))
                .linvel(vector(speed + spin.cross(now.at - middle)))
                .angvel(vector(turns))
                .linear_damping(0.05)
                .angular_damping(LOOSE)
                .additional_solver_iterations(4)
                .ccd_enabled(true);
            let parent = stage.object(*id).and_then(|o| o.parent);
            let on = parent.filter(|_| id != &player);
            parts.push(Part {
                id: *id,
                body: self.world.insert_body(body),
                now,
                was: now,
                on: on.map(|on| (part(Some(on)), places[&on].turn)),
            });
        }
        // What a limb is on can be a bone that goes with another.
        for at in 0..parts.len() {
            if let Some((on, turn)) = parts[at].on {
                parts[at].on = Some((on, parts[on].now.turn.inverse() * turn));
            }
        }
        let on = |id: ObjectId| {
            let at = part(Some(id));
            (at, parts[at].now.to(places[&id]))
        };
        let strays = strays.iter().filter_map(|(id, _)| {
            Some(Stray {
                id: *id,
                limb: on(*id),
                on: on(stage.object(*id)?.parent?),
            })
        });
        let strays: Vec<Stray> = strays.collect();

        // Limbs go through each other, but not through anything else.
        let limbs = InteractionGroups::all()
            .with_memberships(Group::GROUP_2)
            .with_filter(!Group::GROUP_2);
        let least = tall * 0.02;
        let mut has = vec![false; parts.len()];
        let mut add = |bodies: &mut Self, at: usize, shape: ColliderBuilder| {
            let shape = shape.friction(GRIP).collision_groups(limbs);
            let body = Some(parts[at].body);
            bodies.world.insert_collider(shape, body);
            has[at] = true;
        };
        for object in stage.objects.iter().filter(|o| own.contains(&o.id)) {
            let at = part(Some(object.id));
            let cube = stage.place(object, frame, &places).cube;
            let from = parts[at].now;
            let long = at.checked_sub(1).map(|joint| &joints[joint]);
            let end = long.filter(|joint| bones[joint.bone] == object.id);
            if let Some(end) = end.and_then(|joint| joint.end) {
                let end = from.turn.inverse() * (end - from.at);
                let wide = cube.scale.min_element() * 0.42;
                let wide = wide.clamp(least, end.length().max(least * 2.5) * 0.4);
                // It ends round, and not past the joint.
                let end = end * (1.0 - wide * 0.5 / end.length().max(wide));
                let start = end.normalize_or_zero() * wide * 0.5;
                let limb =
                    ColliderBuilder::capsule_from_endpoints(vector(start), vector(end), wide);
                add(self, at, limb);
            } else if object.shape == Shape::Bone {
                let size = cube.scale;
                let is_small = size.max_element() < SMALL * tall;
                if is_small || size.min_element() < THIN * tall {
                    continue;
                }
                let half = size * 0.44;
                let edge = half.min_element() * 0.4;
                let half = half - edge;
                let to = from.to(Solid::new(object.id, &cube).place());
                let shape = ColliderBuilder::round_cuboid(half.x, half.y, half.z, edge);
                add(self, at, shape.position(spot(to.at, to.turn)));
            } else {
                let solid = Solid::new(object.id, &cube);
                let to = from.to(solid.place());
                let shape = collider(&solid, least * 0.5, true).position(spot(to.at, to.turn));
                add(self, at, shape);
            }
        }
        for at in (0..has.len()).filter(|at| !has[*at]) {
            let ball = ColliderBuilder::ball(tall * 0.06).collision_groups(limbs);
            self.world.insert_collider(ball, Some(parts[at].body));
        }

        // The first has the hips, and more when there is no spine.
        let first = 1.0 - joints.iter().map(|joint| joint.share).sum::<f32>();
        let shares = joints.iter().map(|joint| joint.share);
        for (part, share) in parts.iter().zip([first].into_iter().chain(shares)) {
            let colliders = self.world.bodies.get(part.body);
            let colliders = colliders.map_or(Vec::new(), |body| body.colliders().to_vec());
            let sizes = colliders
                .iter()
                .filter_map(|at| self.world.colliders.get(*at));
            let size: f32 = sizes.map(|collider| collider.volume()).sum();
            for at in colliders.iter().filter(|_| !joints.is_empty()) {
                if let Some(collider) = self.world.colliders.get_mut(*at) {
                    collider.set_density(share * weight / STRONG / size.max(1e-9));
                }
            }
        }

        for (at, joint) in joints.iter().enumerate() {
            let own = &parts[at + 1];
            let Some((on, _)) = own.on else { continue };
            let from = &parts[on];
            let here = |place: Place, turn: Quat| {
                let to = place.to(Place {
                    at: own.now.at,
                    turn,
                });
                spot(to.at, to.turn)
            };
            let fixed = [
                JointAxesMask::ANG_X,
                JointAxesMask::ANG_Y,
                JointAxesMask::ANG_Z,
            ];
            let fixed = fixed.into_iter().zip(&joint.limits);
            let fixed = fixed.filter(|(_, limits)| limits.is_none());
            let locked = fixed.fold(JointAxesMask::LIN_AXES, |all, (axis, _)| all | axis);
            let mut holds = GenericJointBuilder::new(locked)
                .contacts_enabled(false)
                .local_frame1(here(from.now, joint.middle))
                .local_frame2(here(own.now, joint.now));
            let turn = joint.middle.inverse() * joint.now;
            let turn = if turn.w < 0.0 { -turn } else { turn };
            let turn = turn
                .xyz()
                .to_array()
                .map(|part| part.clamp(-1.0, 1.0).asin() * 2.0);
            for ((axis, limits), now) in TURNS.into_iter().zip(joint.limits).zip(turn) {
                if let Some([low, high]) = limits {
                    // One that is past them already isn't torn back.
                    let limits = [low.min(now - 0.01), high.max(now + 0.01)];
                    holds = holds.limits(axis, limits).motor_velocity(axis, 0.0, STIFF);
                }
            }
            let (from, own) = (from.body, own.body);
            let bodies = &mut self.world;
            bodies.impulse_joints.insert(from, own, holds, true);
        }
        self.walkers[who].limp = Some(Limp { parts, strays });
        self.stop_things(who, false);
    }

    /// Have the limbs come to rest when the middle has.
    pub(super) fn calm_down(&mut self) {
        for walker in &self.walkers {
            let Some(limp) = &walker.limp else { continue };
            let speed = self.world.bodies.get(limp.parts[0].body);
            let speed = speed.map_or(0.0, |body| vec3(body.linvel()).length());
            let calm = if speed < walker.tall * 0.15 {
                CALM
            } else {
                LOOSE
            };
            for part in &limp.parts {
                if let Some(body) = self.world.bodies.get_mut(part.body) {
                    body.set_angular_damping(calm);
                }
            }
        }
    }

    /// Whether loose things stop at a walker.
    pub fn stop_things(&mut self, who: usize, stops: bool) {
        if let Some(body) = self.world.bodies.get_mut(self.walkers[who].body) {
            body.set_enabled(stops);
        }
    }

    pub fn is_limp(&self, who: usize) -> bool {
        self.walkers[who].limp.is_some()
    }

    /// Whether there is anything to work out.
    pub fn are_needed(&self) -> bool {
        !self.loose.is_empty() || self.walkers.iter().any(|walker| walker.limp.is_some())
    }

    /// Have a walker not be limp any more.
    pub fn recover(&mut self, who: usize) {
        let limp = self.walkers[who].limp.take();
        for part in limp.into_iter().flat_map(|limp| limp.parts) {
            self.world.remove_body_with_colliders(part.body, true);
        }
        self.stop_things(who, true);
    }

    /// Where a limp walker lies: under its middle.
    pub fn lies(&self, who: usize) -> Option<Vec3> {
        let parts = &self.walkers[who].limp.as_ref()?.parts;
        let bodies = parts.iter().map(|part| part.body);
        let colliders = bodies.filter_map(|body| Some(self.world.bodies.get(body)?.colliders()));
        let boxes = colliders.flatten().filter_map(|at| {
            let collider = self.world.colliders.get(*at)?;
            Some(collider.compute_aabb().mins.y)
        });
        let low = boxes.fold(f32::INFINITY, f32::min);
        let middle = self.world.bodies.get(parts.first()?.body)?;
        Some(vec3(middle.center_of_mass()).with_y(low.max(0.0)))
    }

    /// Pose who is limp in `stage`, like [`Self::show`].
    pub(super) fn show_limp(&self, stage: &mut Document, along: f32) {
        for limp in self.walkers.iter().filter_map(|w| w.limp.as_ref()) {
            limp.show(stage, along);
        }
    }
}

impl Limp {
    fn show(&self, stage: &mut Document, along: f32) {
        let now = |part: &Part| part.was.mix(part.now, along);
        for part in &self.parts {
            let Ok(object) = stage.find(part.id) else {
                continue;
            };
            let place = now(part);
            let turn = match part.on {
                // It stays as long as it was, whatever the joints give.
                Some((on, base)) => (now(&self.parts[on]).turn * base).inverse() * place.turn,
                None => {
                    object.position = Track::new(place.at);
                    place.turn
                }
            };
            object.rotation = Track::new(degrees_near(turn, Vec3::ZERO));
        }
        for stray in &self.strays {
            let [place, on] = [stray.limb, stray.on].map(|(at, from)| {
                let part = now(&self.parts[at]);
                part.on(from.at, from.turn)
            });
            if let Ok(object) = stage.find(stray.id) {
                let place = on.to(place);
                object.position = Track::new(place.at);
                object.rotation = Track::new(degrees_near(place.turn, Vec3::ZERO));
            }
        }
    }
}
