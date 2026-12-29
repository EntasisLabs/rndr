//! Walking around in a scene as one of its characters.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use super::blocks::{smooth, Limb, Pose};
use super::role::role_in;
use super::*;
use crate::presentation::{
    CameraRelativeLayers, CameraRigOutput, Interactable, InteractionPrompt, InteractionScanner,
    PerspectiveMode, PerspectivePreset, PresentationCamera, StairSlopeSolver, TraversalConfig,
};

mod around;
mod bodies;
mod changes;
mod enemies;
mod fade;
mod fighter;
mod figure;
mod gait;
mod hero;
mod limbs;
mod noises;
mod pair;
mod plan;
mod punch;
mod rules;
mod solid;
pub use pair::PairSolve;
pub use plan::{Footprint, NewsItem};
mod sparks;
mod spawn;
mod talk;
#[cfg(test)]
mod tests;
mod together;

use bodies::Bodies;
pub use changes::Question;
use enemies::Enemies;
use fade::Faded;
pub use fade::Hides;
use fighter::Who;
pub use fighter::{Attack, Strength};
use figure::Figure;
use gait::Cast;
use hero::{Health, Hero, Rising};
use limbs::Limbs;
pub use noises::Moment;
use punch::Fists;
use rules::Rules;
pub use rules::{Happening, Phase, PlayEvent, Score};
use solid::{everything, Solid};
use sparks::Sparks;
use talk::Talk;
pub use talk::{Feeling, Line, Spoken};

/// The longest a step takes. One this short can't get through a wall. When things
/// are loose or there are enemies, every step takes this long.
const STEP: f32 = 1.0 / 120.0;
/// How fast something without animations goes, in its heights a second.
const WALK: f32 = 0.9;
const RUN: f32 = 2.4;
/// In heights: how high a character jumps, and anything else, which gets onto what
/// is as high as itself.
const JUMP: f32 = 0.68;
const HOP: f32 = 1.05;
/// What it falls faster by each second, in heights.
const GRAVITY: f32 = 11.0;
/// A slope is ground when its way up is at least this much up.
const LEVEL: f32 = 0.6;
/// A jump asked for this long before landing, or this long after an edge, is
/// still a jump.
const LENIENT: f32 = 0.12;
/// How much of its height it goes down at once to stay on the ground.
const STAIR: f32 = 0.12;
/// How long what it stands on takes to get used to its weight.
const SETTLES: f32 = 0.5;
/// How long it takes to get up.
const RISE: f32 = 0.45;
/// How long the view stays where it was turned to by hand.
const HANDS_OFF: f32 = 1.5;
/// In heights: how far below its feet it still touches what is flat on the floor.
const SOLE: f32 = 0.02;

/// What the player does with the controls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    /// Where to go, as seen by the camera: right along X, and ahead along Y. One
    /// longer than 1 counts as 1.
    pub go: Vec2,
    /// Run instead of walking.
    pub run: bool,
    /// Jump was just pressed.
    pub jump: bool,
    /// Punch was just pressed.
    pub punch: bool,
    /// Hold the arms up, which keeps most of a hit off.
    pub block: bool,
}

/// A word for a hit, and how far it is, as [`Cast::strike`] has it.
type Swing = (&'static str, f32);

/// A character that walks around in a copy of a [`Document`], which itself stays
/// as it is.
///
/// Its animations are found by their names: one for `idle`, `walk`, `run` and
/// `jump`. Someone made of shapes needs none when the parts have names: `Left thigh`,
/// `Left shin` and `Left foot`, `Left upper arm` and `Left forearm`, the same with
/// `Right`, and `Chest`. Everything else goes on as the timeline has it, again and again, and is
/// solid. What the character stands on takes it along. What is
/// [loose](Role::Loose) falls, and goes where it is pushed.
///
/// What happens throws up [sparks](crate::Spark) and dust, and coins and the goal
/// glow, unless they were given a [`Look`].
///
/// The [`Role`]s of its objects make it a game. Coins are taken, and the last one
/// opens the doors. A danger costs a life, and then it goes on from the last
/// checkpoint. The goal wins. [`Self::score`] says how it stands.
///
/// An [enemy](Role::Enemy) does what the timeline has it do, or stands about, until
/// it sees the player. Then it comes closer, on ways around walls and ledges, and
/// draws back before it hits, which costs a life unless the player gets away. It has
/// animations by the same names, and one with `punch`, `attack` or `hit` in its name.
/// The player hits it with [`Controls::punch`], and twice is enough.
///
/// ```
/// use std::time::Duration;
/// use rndr_motion::{glam::Vec2, Controls, Object, Play, Project};
/// use rndr_core::Color;
///
/// let mut project = Project::default();
/// project.add(Object::cube("Hero", Color::WHITE)).unwrap();
/// let mut play = Play::new(project.document(), None, 0.0).unwrap();
/// let start = play.feet();
/// let go = Controls { go: Vec2::Y, ..Controls::default() };
/// play.step(Duration::from_millis(500), go);
/// assert!(play.feet().distance(start) > 0.05);
/// ```
pub struct Play {
    /// The copy.
    stage: Document,
    frame: f32,
    /// Who is played. There is always one.
    heroes: Vec<Hero>,
    /// All that is a part of someone who walks. None of it is in their way like the
    /// rest of the scene.
    walkers: HashSet<ObjectId>,
    faded: Faded,
    camera: OrbitCamera,
    /// How far the camera would like to be, when nothing is in between.
    away: f32,
    /// From where it looks, when that stays.
    fixed: Option<Vec3>,
    /// Seconds since the view was turned by hand.
    turned: f32,
    /// How much the picture shakes.
    shakes: f32,
    rules: Rules,
    /// Heroes can hit each other.
    rivals: bool,
    enemies: Enemies,
    /// What is loose, when anything is.
    bodies: Option<Bodies>,
    /// All steps take as long.
    even: bool,
    monitor: pair::Monitor,
    /// Time that has gone by, but not yet in a step.
    owed: f32,
    sparks: Sparks,
    /// Where something loose hit something since the last time that was told, and how
    /// hard.
    bumps: Vec<(Vec3, f32)>,
    swings: noises::Swings,
    /// How long the last step was.
    lately: Duration,
    told: changes::Told,
    talk: Talk,
    /// Optional first-person / third-person presentation camera rig.
    presentation_rig: Option<PresentationCamera>,
    /// Most recent evaluated output from [`Self::presentation_rig`].
    rig_output: Option<CameraRigOutput>,
    /// World-space interactables scanned during [`Self::step_presentation`].
    interactables: Vec<Interactable>,
    /// Sticky focus and tap/hold interaction scanner.
    scanner: InteractionScanner,
    /// Currently focused interaction prompt, if any.
    active_prompt: Option<InteractionPrompt>,
    /// Camera-relative locomotion and viewmodel animation layer weights.
    camera_layers: CameraRelativeLayers,
    /// Configurable stair/slope traversal solver.
    traversal: StairSlopeSolver,
    /// Reduced-motion accessibility preference forwarded to the presentation rig.
    reduced_motion: bool,
}

impl Play {
    /// Start where things are on `frame`.
    ///
    /// The player is the character that `picked` is a part of, or else the first
    /// character with bones to move. Without any, or when `picked` is a part of a
    /// [`Role::Hero`], it is what `picked` is a part of, or the first
    /// object. What isn't [solid](Role::is_solid), such as a danger, is never the
    /// player. `None` when there is nothing.
    pub fn new(document: &Document, picked: Option<ObjectId>, frame: f32) -> Option<Self> {
        let mut stage = document.clone();
        let characters = &document.characters;
        let of = |id: ObjectId| {
            let mut chain = document.chain(Some(id));
            chain.find_map(|part| characters.iter().position(|c| c.bones.contains(&part.id)))
        };
        // Someone who is a danger, say, is there for the player to meet.
        let plays = |at: &usize| document.role(characters[*at].bones[0]).is_solid();
        // A tree or a rock from a file has a single bone.
        let moves = |at: &usize| characters[*at].bones.len() > 1;
        let is_hero = |id: ObjectId| {
            let mut chain = document.chain(Some(id));
            chain.any(|part| document.role(part.id) == Role::Hero)
        };
        let character = picked.and_then(of).filter(plays);
        let character = character.or_else(|| {
            let mut all = (0..characters.len()).filter(|at| plays(at) && moves(at));
            all.next().filter(|_| !picked.is_some_and(is_hero))
        });
        let player = match character {
            Some(at) => *characters[at].bones.first()?,
            None => {
                let plays = |id: &ObjectId| document.role(*id).is_solid();
                let picked = picked.filter(|id| document.object(*id).is_some() && plays(id));
                let mut all = document.objects.iter().map(|o| o.id);
                let any = picked.or_else(|| all.find(plays))?;
                document.chain(Some(any)).last()?.id
            }
        };

        let mut ids = vec![player];
        let played = document.objects.iter().map(|o| o.id);
        let played = played.filter(|id| document.role(*id) == Role::Hero);
        for id in played.filter(|id| rules::is_body(document, *id)) {
            let whole = rules::whole(document, id, Role::Hero);
            if !ids.contains(&whole) {
                ids.push(whole);
            }
        }
        let mut heroes: Vec<Hero> = Vec::new();
        for id in ids {
            // One can be a part of another.
            if heroes.iter().any(|hero| hero.own.contains(&id)) {
                continue;
            }
            let character = characters.iter().find(|c| c.bones[0] == id);
            let figure = Figure::free(&mut stage, id, character, frame);
            heroes.extend(figure.map(Hero::new));
        }
        let first = heroes.first()?;
        let own: HashSet<ObjectId> = heroes.iter().flat_map(|h| &h.own).copied().collect();
        let enemies = Enemies::new(&mut stage, &own, frame);
        let walkers: HashSet<_> = own.iter().copied().chain(enemies.parts()).collect();
        let camera = OrbitCamera {
            yaw: first.facing + std::f32::consts::PI,
            pitch: if heroes.len() > 1 { 0.45 } else { 0.28 },
            distance: first.tall.max(0.5) * 2.7,
            target: first.feet + Vec3::Y * first.tall * EYES,
            ..OrbitCamera::default()
        };
        let start = (document.clone(), picked, frame);
        let rules = Rules::new(start, &own, enemies.len(), first.feet, first.facing);
        let sparks = Sparks::new(&stage, &walkers);
        let from = first.feet.y;
        let mut play = Self {
            stage,
            frame,
            walkers,
            faded: Faded::default(),
            away: camera.distance,
            camera,
            fixed: None,
            turned: f32::INFINITY,
            shakes: 0.0,
            rules,
            rivals: false,
            even: heroes.len() > 1 || !enemies.is_empty(),
            heroes,
            enemies,
            bodies: None,
            monitor: pair::Monitor::default(),
            owed: 0.0,
            sparks,
            bumps: Vec::new(),
            swings: noises::Swings::default(),
            lately: Duration::ZERO,
            told: changes::Told::default(),
            talk: Talk::default(),
            presentation_rig: None,
            rig_output: None,
            interactables: Vec::new(),
            scanner: InteractionScanner::new(),
            active_prompt: None,
            camera_layers: CameraRelativeLayers::default(),
            traversal: StairSlopeSolver::default(),
            reduced_motion: false,
        };
        if Bodies::are_in(&play.stage, &play.walkers) {
            play.bodies = Some(play.make_bodies());
        }
        for at in play.here() {
            play.get_out(at);
        }
        let (mut solids, _) = play.shapes();
        solids.extend(
            play.bodies
                .iter()
                .flat_map(|bodies| bodies.solids().iter().cloned()),
        );
        play.enemies.get_out(&solids);
        play.camera.target.y += play.heroes[0].feet.y - from;
        for hero in &mut play.heroes {
            hero.was = hero.feet;
        }
        play.mark_start();
        play.look_at_all(None);
        play.step(Duration::ZERO, Controls::default());
        Some(play)
    }

    /// The first hero: what everything else of them is attached to.
    pub fn player(&self) -> ObjectId {
        self.lead().player
    }

    /// Where the first hero stands.
    pub fn feet(&self) -> Vec3 {
        self.lead().feet
    }

    /// Whether the first hero stands on something.
    pub fn is_on_ground(&self) -> bool {
        self.lead().ground.is_some()
    }

    /// What the first hero touches that isn't [solid](Role::is_solid). Of another
    /// character it is the first bone. A coin is touched once, and then gone. Enemies
    /// aren't in it.
    pub fn touching(&self) -> &[ObjectId] {
        &self.lead().touching
    }

    /// The names of the animations that a character should have and hasn't.
    pub fn missing(&self) -> Vec<&'static str> {
        self.lead().cast.as_ref().map_or(Vec::new(), Cast::missing)
    }

    /// Which of the heroes weren't taken out.
    fn here(&self) -> Vec<usize> {
        let all = 0..self.heroes.len();
        all.filter(|at| !self.heroes[*at].gone).collect()
    }

    /// The first of those.
    fn lead(&self) -> &Hero {
        let mut here = self.heroes.iter().filter(|hero| !hero.gone);
        here.next().unwrap_or(&self.heroes[0])
    }

    /// Turn the view, by radians.
    pub fn look(&mut self, yaw: f32, pitch: f32) {
        if let Some(rig) = &mut self.presentation_rig {
            rig.apply_look(yaw, pitch);
            self.turned = 0.0;
            self.refresh_presentation(0.0);
        } else {
            self.camera.orbit(yaw, pitch);
            self.camera.pitch = self.camera.pitch.clamp(-0.5, 1.35);
            self.turned = 0.0;
        }
    }

    /// What it is seen from.
    pub fn camera(&self) -> OrbitCamera {
        self.shaken()
    }

    /// Multiply how far away the camera is by `factor`.
    pub fn zoom(&mut self, factor: f32) {
        self.away = (self.away * factor).clamp(self.lead().tall * 0.8, self.lead().tall * 8.0);
    }

    /// Enables or smoothly transitions the presentation camera rig to `preset`.
    ///
    /// When creating the presentation rig for the first time, its initial yaw and
    /// pitch are synchronized from the current camera so the view does not snap.
    pub fn set_perspective(&mut self, preset: PerspectivePreset) {
        if let Some(rig) = &mut self.presentation_rig {
            rig.set_mode(preset);
        } else {
            let mut rig = PresentationCamera::new(preset);
            rig.set_angles(self.camera.yaw, self.camera.pitch);
            rig.set_reduced_motion(self.reduced_motion);
            self.presentation_rig = Some(rig);
        }
        self.refresh_presentation(0.0);
    }

    /// Ensures the presentation camera rig is active (starting from third-person),
    /// cycles `ThirdPerson -> OverShoulder -> FirstPerson -> ThirdPerson`, and
    /// returns the new target [`PerspectiveMode`].
    pub fn cycle_perspective(&mut self) -> PerspectiveMode {
        if self.presentation_rig.is_none() {
            let mut rig = PresentationCamera::new(PerspectivePreset::third_person());
            rig.set_angles(self.camera.yaw, self.camera.pitch);
            rig.set_reduced_motion(self.reduced_motion);
            self.presentation_rig = Some(rig);
        }
        let mode = if let Some(rig) = &mut self.presentation_rig {
            rig.cycle_mode();
            rig.mode()
        } else {
            PerspectiveMode::ThirdPerson
        };
        self.refresh_presentation(0.0);
        mode
    }

    /// Returns the active target [`PerspectiveMode`], or `None` when using the
    /// default follow camera without a presentation rig.
    pub fn perspective(&self) -> Option<PerspectiveMode> {
        self.presentation_rig.as_ref().map(PresentationCamera::mode)
    }

    /// Enables or disables reduced-motion mode on the presentation camera rig,
    /// zeroing walk head-bob and sway when `true`.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
        if let Some(rig) = &mut self.presentation_rig {
            rig.set_reduced_motion(reduced);
        }
    }

    /// Configures the stair and slope traversal solver parameters.
    pub fn set_traversal_config(&mut self, config: TraversalConfig) {
        self.traversal = StairSlopeSolver::new(config);
    }

    /// Returns the active stair and slope traversal configuration.
    pub fn traversal_config(&self) -> TraversalConfig {
        self.traversal.config
    }

    /// Registers or updates a world-space [`Interactable`] for prompt scanning.
    pub fn add_interactable(&mut self, interactable: Interactable) {
        if let Some(existing) = self
            .interactables
            .iter_mut()
            .find(|item| item.id == interactable.id)
        {
            *existing = interactable;
        } else {
            self.interactables.push(interactable);
        }
    }

    /// Removes all registered interactables and clears any active interaction prompt.
    pub fn clear_interactables(&mut self) {
        self.interactables.clear();
        self.scanner.reset();
        self.active_prompt = None;
    }

    /// Returns the currently focused [`InteractionPrompt`], if any.
    pub fn interaction_prompt(&self) -> Option<&InteractionPrompt> {
        self.active_prompt.as_ref()
    }

    /// Returns the latest camera-relative locomotion and viewmodel layer weights.
    pub fn camera_relative_layers(&self) -> CameraRelativeLayers {
        self.camera_layers
    }

    /// Returns the latest evaluated [`CameraRigOutput`], if a presentation rig is active.
    pub fn camera_rig_output(&self) -> Option<CameraRigOutput> {
        self.rig_output
    }

    /// Advances gameplay, presentation camera transitions and wall collision,
    /// camera-relative animation layer weights, and interaction prompt scanning.
    pub fn step_presentation(
        &mut self,
        passed: Duration,
        controls: Controls,
        look_delta: Vec2,
        interact_pressed: bool,
        interact_held: bool,
    ) {
        if look_delta.is_finite() && look_delta != Vec2::ZERO {
            self.look(look_delta.x, look_delta.y);
        }
        self.advance(passed, &[controls]);
        let dt = passed.as_secs_f32();
        let solids = self.presentation_solids();
        self.refresh_presentation_with_solids(dt, &solids);

        if self.interactables.is_empty() {
            self.scanner.reset();
            self.active_prompt = None;
            return;
        }
        let (eye, forward) = match self.rig_output {
            Some(output) => (output.eye, output.forward),
            None => {
                let eye = self.camera.eye();
                (eye, (self.camera.target - eye).normalize_or_zero())
            }
        };
        self.active_prompt = self.scanner.scan(
            eye,
            forward,
            &self.interactables,
            interact_pressed,
            interact_held,
            dt,
            |from, to| has_line_of_sight(&solids, from, to),
        );
    }

    /// Static solid colliders in the scene (excluding characters and loose bodies)
    /// used for camera wall-collision and interaction line-of-sight probes.
    fn presentation_solids(&self) -> Vec<Solid> {
        let frame = self.shown();
        let places = self.stage.places(frame);
        let bodies = self.bodies.as_ref();
        let objects = self.stage.by_id();
        everything(&self.stage, &self.walkers, frame, &places)
            .filter(|solid| {
                role_in(&objects, solid.id).is_solid()
                    && bodies.is_none_or(|bodies| !bodies.has(solid.id))
                    && objects
                        .get(&solid.id)
                        .is_none_or(|object| object.look.is_none_or(|look| look.opacity > 0.0))
            })
            .collect()
    }

    /// Refreshes the presentation camera output and camera-relative layer weights.
    fn refresh_presentation(&mut self, dt: f32) {
        let solids = self.presentation_solids();
        self.refresh_presentation_with_solids(dt, &solids);
    }

    fn refresh_presentation_with_solids(&mut self, dt: f32, solids: &[Solid]) {
        let lead_idx = self.first();
        let anchor_feet = self.stands(lead_idx);
        let hero = &self.heroes[lead_idx];
        let character_height = hero.tall;
        let horizontal_speed = hero.speed.with_y(0.0).length();
        let on_ground = hero.ground.is_some();
        let character_yaw = hero.facing;
        let world_velocity = hero.speed;
        let [walk_pace, run_pace] = self.paces(lead_idx);
        let max_speed = run_pace.max(walk_pace).max(0.1);

        if let Some(rig) = &mut self.presentation_rig {
            let output = rig.update(
                dt,
                anchor_feet,
                character_height,
                horizontal_speed,
                on_ground,
                |origin, dir, max_dist| raycast_solids(solids, origin, dir, max_dist),
            );
            self.camera = output.camera;
            self.rig_output = Some(output);
            self.camera_layers =
                CameraRelativeLayers::compute(&output, character_yaw, world_velocity, max_speed);
        } else {
            let eye = self.camera.eye();
            let forward = (self.camera.target - eye).normalize_or_zero();
            let right = self.ways()[1];
            let fallback = CameraRigOutput {
                camera: self.camera,
                eye,
                forward,
                right,
                fov_degrees: self.camera.fov_y.to_degrees(),
                hide_local_head: false,
                fp_weight: 0.0,
            };
            self.rig_output = None;
            self.camera_layers =
                CameraRelativeLayers::compute(&fallback, character_yaw, world_velocity, max_speed);
        }
    }

    /// Collapse the lead hero's head, neck, and hair cubes when the camera is close
    /// enough that they would clip the near plane (such as first-person mode).
    fn hide_first_person_head(&self, scene: &mut Scene3d) {
        if !self.rig_output.is_some_and(|output| output.hide_local_head) {
            return;
        }
        let lead = self.lead();
        for (at, object) in self.stage.objects.iter().enumerate() {
            if lead.own.contains(&object.id) && is_local_head_part(&object.name) {
                if let Some(cube) = scene.cubes.get_mut(at) {
                    cube.scale = Vec3::ZERO;
                }
            }
        }
    }

    /// The scene now, seen from behind the player.
    pub fn scene(&self) -> Scene3d {
        let mut scene = self.stage.scene(self.shown(), self.shaken());
        self.animate_talk(&mut scene);
        self.dress(&mut scene);
        self.show_faded(&mut scene);
        self.blink(&mut scene);
        self.hide_first_person_head(&mut scene);
        scene
    }

    /// Let time go by.
    pub fn step(&mut self, passed: Duration, controls: Controls) {
        self.step_all(passed, &[controls]);
    }

    /// The same for several who are played, each with what they do, in the order of
    /// [`heroes`](Self::heroes). Nobody plays those that are left over.
    pub fn step_all(&mut self, passed: Duration, controls: &[Controls]) {
        self.advance(passed, controls);
        if self.presentation_rig.is_some() {
            self.refresh_presentation(passed.as_secs_f32());
        }
    }

    /// All of a step but for the camera of a [perspective](Self::set_perspective).
    fn advance(&mut self, passed: Duration, controls: &[Controls]) {
        self.monitor.batch.clear();
        self.fade(passed.as_secs_f32());
        self.lately = passed;
        self.told.begin();
        self.go_on(passed, controls);
        self.sparkle(passed.as_secs_f32());
    }

    fn go_on(&mut self, passed: Duration, asked: &[Controls]) {
        let passed = passed.as_secs_f32();
        self.rules.begin();
        let holds = self.speak(passed, asked);
        self.hold_back(holds);
        let mut controls = vec![Controls::default(); self.heroes.len()];
        for (at, asked) in self.here().into_iter().zip(asked) {
            let hero = &mut self.heroes[at];
            let reels = matches!(hero.health, Health::Reels(_));
            if hero.is_up() && !reels && self.rules.plays() && !holds {
                controls[at] = *asked;
            }
            hero.guards = controls[at].block && hero.ground.is_some();
            if controls[at].jump {
                hero.asked = 0.0;
            }
            if controls[at].punch {
                hero.fists.ask();
            }
        }
        let others = if self.even {
            self.go_steps(passed, &controls)
        } else {
            self.pass(passed);
            let (mut solids, others) = self.shapes();
            // Only one is played then.
            self.fence(0, &mut solids, &others);
            self.ride(0, &solids);
            let steps = (passed / STEP).ceil();
            for _ in 0..steps as u32 {
                self.walk(0, passed / steps, controls[0], &solids);
                self.punch(0, passed / steps);
            }
            others
        };
        for at in self.here() {
            let limp = self.limp(at);
            let hero = &mut self.heroes[at];
            let top = if limp {
                hero.wide
            } else {
                hero.tall - hero.wide
            };
            let sole = hero.feet.y - hero.tall * SOLE;
            let ends = [hero.wide, top].map(|up| sole + up);
            let near = others.iter().filter(|other| {
                let out = other.away_from(hero.feet, ends, hero.wide);
                out.is_some()
            });
            hero.touching = near.map(|other| other.id).collect();
        }
        self.swish(passed, &others);
        self.judge(passed, &others);
        for (at, hard, who) in self.enemies.go_on(passed) {
            self.tell_of(PlayEvent::Stepped, at, hard, Some(who));
        }
        for (at, hard) in std::mem::take(&mut self.bumps) {
            self.tell_of(PlayEvent::Bumped, at, hard, None);
        }
        let (frame, along) = (self.shown(), self.along());
        self.enemies.show(&mut self.stage, frame, along);
        for at in self.here() {
            self.animate(at, passed);
        }
        self.listen(passed, holds);
        self.follow(passed, &controls);
    }

    /// Have the arms and legs of a hero go on.
    fn animate(&mut self, at: usize, passed: f32) {
        let leaves = (2.0 * GRAVITY * self.jump(at)).sqrt() * self.heroes[at].tall;
        let limp = self.limp(at);
        let hero = &mut self.heroes[at];
        let (flat, up) = (hero.speed.with_y(0.0).length(), hero.speed.y);
        if let Some(rising) = &mut hero.rising {
            rising.passed += passed;
            if rising.passed >= RISE {
                hero.rising = None;
            }
        }
        if limp {
            return;
        }
        // Nobody sees the moment between two stairs.
        let air = hero.ground.is_none() && hero.off_ground > 0.05;
        // A jump goes from its way up to the same way down.
        let flight = air.then(|| (0.5 - 0.5 * up / leaves).clamp(0.0, 1.0));
        let trod = match (&mut hero.cast, &mut hero.limbs) {
            (Some(cast), _) => {
                cast.guard(hero.guards, passed);
                cast.go_on(passed, flat, flight)
            }
            (None, Some(limbs)) => limbs.go_on(passed, flat, flight),
            (None, None) => None,
        };
        if let Some(hard) = trod {
            let (feet, who) = (hero.feet, Some(hero.player));
            self.tell_of(PlayEvent::Stepped, feet, hard, who);
        }
        self.pose(at);
    }

    /// Have the timeline go on. Whether it started over.
    fn pass(&mut self, passed: f32) -> bool {
        self.frame += passed * self.stage.fps as f32;
        let over = self.frame > self.stage.last_frame as f32;
        if over {
            self.frame %= self.stage.last_frame as f32;
        }
        over
    }

    /// Have all steps take as long from now on.
    fn go_even(&mut self) {
        if !self.even {
            self.even = true;
            self.owed = 0.0;
            for hero in &mut self.heroes {
                hero.was = hero.feet;
            }
        }
    }

    fn make_bodies(&mut self) -> Bodies {
        self.go_even();
        let heroes = self.heroes.iter().map(|hero| [hero.tall, hero.wide]);
        let sizes: Vec<[f32; 2]> = heroes.chain(self.enemies.sizes()).collect();
        let mut bodies = Bodies::new(&mut self.stage, &self.walkers, self.frame, &sizes);
        let stand = self.heroes.iter().map(|hero| !hero.gone);
        for (at, stands) in stand.chain(self.enemies.stand()).enumerate() {
            bodies.stop_things(at, stands);
        }
        bodies
    }

    fn limp(&self, at: usize) -> bool {
        self.bodies.as_ref().is_some_and(|b| b.is_limp(at))
    }

    /// Which one [`lead`](Self::lead) is.
    fn first(&self) -> usize {
        self.here().first().copied().unwrap_or(0)
    }

    /// Whether the first hero has [collapsed](Self::collapse).
    pub fn is_limp(&self) -> bool {
        self.limp(self.first())
    }

    /// Have the first hero fall limp, from its pose and speed now. The controls do
    /// nothing until it [recovers](Self::recover), and [`Self::feet`] is the place
    /// under it.
    pub fn collapse(&mut self) {
        self.go_limp(self.first());
    }

    /// Have the first hero, who collapsed, get up where its feet are now.
    pub fn recover(&mut self) {
        self.get_well(self.first());
    }

    fn go_limp(&mut self, at: usize) {
        if self.limp(at) {
            return;
        }
        let mut bodies = match self.bodies.take() {
            Some(bodies) => bodies,
            None => self.make_bodies(),
        };
        let (stage, frame) = (&self.stage, self.frame);
        let hero = &mut self.heroes[at];
        bodies.collapse(at, stage, &hero.own, hero.player, frame, hero.speed);
        self.bodies = Some(bodies);
        hero.rising = None;
        hero.ground = None;
        hero.fists.stop();
    }

    /// Have a hero who is limp get up where their feet are now.
    fn get_well(&mut self, at: usize) {
        let Some(bodies) = self.bodies.as_mut().filter(|b| b.is_limp(at)) else {
            return;
        };
        let hero = &mut self.heroes[at];
        let lay = bodies.lies(at).unwrap_or(hero.feet);
        bodies.recover(at);
        self.bodies.take_if(|bodies| !bodies.are_needed());
        let moved = lay.distance(hero.feet) > hero.tall * 0.01;
        let root = self.stage.places(self.frame)[&hero.player];
        if !moved {
            // It gets up over its feet, and doesn't spin round.
            let front = hero.cast.as_ref().map_or(0.0, Cast::front);
            let was = Place {
                at: Vec3::ZERO,
                turn: Quat::from_rotation_y(-front) * hero.root.turn,
            };
            let left = root.turn * (was.turn.inverse() * Vec3::X);
            let ahead = left.cross(Vec3::Y);
            if ahead.length() > 0.3 {
                hero.facing = ahead.x.atan2(ahead.z);
            }
        }
        hero.speed = Vec3::ZERO;
        hero.asked = f32::INFINITY;
        hero.ground = None;
        self.get_out(at);
        let hero = &mut self.heroes[at];
        hero.was = hero.feet;
        let from = Place {
            at: if moved { lay } else { hero.feet },
            turn: Quat::from_rotation_y(hero.facing),
        };
        let root = from.to(root);
        let pose = hero.cast.as_ref().map(|cast| {
            let mut pose = cast.held(&self.stage, self.frame);
            (pose[0].at, pose[0].turn) = (root.at, root.turn);
            pose
        });
        hero.rising = Some(Rising {
            root,
            pose,
            passed: 0.0,
        });
        self.pose(at);
    }

    /// Get out of what it is in the middle of, on top of that.
    fn get_out(&mut self, at: usize) {
        let (mut solids, others) = self.shapes();
        self.fence(at, &mut solids, &others);
        solids.extend(
            self.bodies
                .iter()
                .flat_map(|bodies| bodies.solids().iter().cloned()),
        );
        for _ in 0..1000 {
            let from = self.heroes[at].feet;
            if self.push(at, &solids) {
                break;
            }
            // Between two things it wouldn't get anywhere.
            if self.heroes[at].feet.y <= from.y {
                self.heroes[at].feet = from + Vec3::Y * self.heroes[at].tall * 0.1;
            }
        }
    }

    /// Take steps of the same length however often this is called, since what is
    /// loose would end up elsewhere otherwise. What isn't solid is returned.
    fn go_steps(&mut self, passed: f32, controls: &[Controls]) -> Vec<Solid> {
        // After a long pause it would never catch up.
        self.owed = (self.owed + passed).min(0.5);
        while self.owed >= STEP {
            self.owed -= STEP;
            let over = self.pass(STEP);
            let (mut solids, others) = self.shapes();
            if let Some(bodies) = &mut self.bodies {
                bodies.steer(&solids, over);
                solids.extend_from_slice(bodies.solids());
            }
            let here = self.here();
            let walks: Vec<usize> = here.iter().copied().filter(|at| !self.limp(*at)).collect();
            for at in here {
                self.heroes[at].was = self.heroes[at].feet;
            }
            for &at in &walks {
                let mut fenced = Vec::new();
                self.fence(at, &mut fenced, &others);
                let all = if fenced.is_empty() {
                    &solids
                } else {
                    fenced.extend_from_slice(&solids);
                    &fenced
                };
                self.ride(at, all);
                self.walk(at, STEP, controls[at], all);
                self.punch(at, STEP);
                self.stay_near(at, all);
            }
            self.fight(&solids);
            // Someone can have been knocked out in the meantime.
            let walks = walks.into_iter().filter(|at| !self.limp(*at));
            for at in walks.collect::<Vec<_>>() {
                let hero = &mut self.heroes[at];
                let Some(bodies) = &mut self.bodies else {
                    break;
                };
                if let Some(Some(on)) = &hero.ground {
                    hero.stood += STEP;
                    let stands = hero.stood > SETTLES && hero.speed == Vec3::ZERO;
                    bodies.carry(on.id, hero.feet, stands);
                } else {
                    hero.stood = 0.0;
                }
            }
            if let Some(bodies) = &mut self.bodies {
                let heroes = self.heroes.iter().map(|hero| hero.feet);
                bodies.step(heroes.chain(self.enemies.feet()));
                self.bumps.append(&mut bodies.bumps);
                for (at, hero) in self.heroes.iter_mut().enumerate() {
                    hero.feet = bodies.lies(at).unwrap_or(hero.feet);
                }
            }
            self.clear_away();
            self.completed_pair();
        }
        let along = self.along();
        if let Some(bodies) = &self.bodies {
            bodies.show(&mut self.stage, along);
        }
        self.shapes().1
    }

    /// How far things look to be from the step before to the last one.
    fn along(&self) -> f32 {
        if self.even {
            self.owed / STEP
        } else {
            1.0
        }
    }

    /// Where the timeline looks to be.
    fn shown(&self) -> f32 {
        let behind = (1.0 - self.along()) * STEP * self.stage.fps as f32;
        if behind > self.frame {
            // It has just started over, or not even started.
            return self.frame;
        }
        self.frame - behind
    }

    /// Where the player looks to be.
    fn stands(&self, at: usize) -> Vec3 {
        self.heroes[at].was.lerp(self.heroes[at].feet, self.along())
    }

    /// Everything that is in the way, and everything else. What is loose isn't in
    /// it when it moves by itself.
    fn shapes(&self) -> (Vec<Solid>, Vec<Solid>) {
        let places = self.stage.places(self.frame);
        let bodies = self.bodies.as_ref();
        let objects = self.stage.by_id();
        let is_solid = |solid: &Solid| role_in(&objects, solid.id).is_solid();
        everything(&self.stage, &self.walkers, self.frame, &places)
            .filter(|solid| bodies.is_none_or(|bodies| !bodies.has(solid.id)))
            .partition(is_solid)
    }

    /// Go along with what it stands on.
    fn ride(&mut self, at: usize, solids: &[Solid]) {
        let Some(Some(was)) = &self.heroes[at].ground else {
            return;
        };
        let Some(now) = solids.iter().find(|s| s.id == was.id) else {
            return;
        };
        let (to, turn) = was.carries(now, self.heroes[at].feet);
        // When the timeline starts over, things are somewhere else at once.
        if to.distance(self.heroes[at].feet) < self.heroes[at].tall * 0.5 {
            self.heroes[at].feet = to;
            self.heroes[at].facing += turn;
        }
        self.heroes[at].ground = Some(Some(now.clone()));
    }

    /// How fast a hero walks and runs.
    fn paces(&self, at: usize) -> [f32; 2] {
        let hero = &self.heroes[at];
        // Nobody gets far behind their own arms.
        let slows = if hero.guards { 0.35 } else { 1.0 };
        let speed = hero.strength.speed * slows;
        self.usual_paces(at).map(|pace| pace * speed)
    }

    /// The same without how strong they are.
    fn usual_paces(&self, at: usize) -> [f32; 2] {
        let cast = self.heroes[at].cast.as_ref().and_then(Cast::paces);
        cast.unwrap_or([WALK * self.heroes[at].tall, RUN * self.heroes[at].tall])
    }

    /// How high it jumps, in its heights.
    fn jump(&self, at: usize) -> f32 {
        if self.heroes[at].cast.is_some() {
            JUMP
        } else {
            HOP
        }
    }

    /// The way ahead and to the right, over the floor.
    fn ways(&self) -> [Vec3; 2] {
        let (sin, cos) = self.camera.yaw.sin_cos();
        [Vec3::new(-sin, 0.0, -cos), Vec3::new(cos, 0.0, -sin)]
    }

    fn walk(&mut self, at: usize, passed: f32, controls: Controls, solids: &[Solid]) {
        let [ahead, right] = self.ways();
        let go = controls.go.clamp_length_max(1.0);
        let go = ahead * go.y + right * go.x;
        let [walk, run] = self.paces(at);
        let wanted = go * if controls.run { run } else { walk };
        let jump = self.jump(at);
        let body_follows_cam = at == self.first()
            && self
                .presentation_rig
                .as_ref()
                .is_some_and(PresentationCamera::body_follows_camera_yaw);
        let hero = &mut self.heroes[at];
        let stands = hero.ground.is_some();
        let flat = hero.speed.with_y(0.0);
        let near = |rate: f32| 1.0 - (-rate * passed).exp();
        let mut flat = flat.lerp(wanted, near(if stands { 12.0 } else { 3.0 }));
        if wanted == Vec3::ZERO && flat.length() < hero.tall * 0.01 {
            flat = Vec3::ZERO;
        }
        if body_follows_cam {
            let cam_facing = ahead.x.atan2(ahead.z);
            hero.facing += wrap(cam_facing - hero.facing) * near(14.0);
        } else if go.length() > 0.01 {
            hero.facing += wrap(go.x.atan2(go.z) - hero.facing) * near(12.0);
        }

        let mut up = hero.speed.y - GRAVITY * hero.tall * passed;
        hero.asked += passed;
        hero.off_ground += passed;
        let mut stays = stands;
        let mut jumps = None;
        if hero.asked < LENIENT && hero.off_ground < LENIENT {
            up = (2.0 * GRAVITY * jump).sqrt() * hero.tall;
            (hero.asked, hero.off_ground, stays) = (f32::INFINITY, f32::INFINITY, false);
            jumps = Some((hero.feet, hero.player));
        }
        // Falling faster, it could get through something thin.
        let most = hero.wide / STEP;
        hero.speed = flat.with_y(up).clamp(Vec3::splat(-most), Vec3::splat(most));
        hero.feet += hero.speed * passed;
        hero.ground = None;
        if let Some((feet, who)) = jumps {
            self.tell_of(PlayEvent::Jumped, feet, 1.0, Some(who));
        }
        self.push(at, solids);
        let hero = &mut self.heroes[at];
        if stays && hero.ground.is_none() {
            // Down a stair or a slope it doesn't fall.
            let (feet, speed) = (hero.feet, hero.speed);
            hero.feet.y -= hero.tall * STAIR;
            self.push(at, solids);
            let hero = &mut self.heroes[at];
            if hero.ground.is_none() {
                (hero.feet, hero.speed) = (feet, speed);
            }
        }
        let hero = &mut self.heroes[at];
        if hero.ground.is_some() {
            hero.off_ground = 0.0;
        }
    }

    /// Get out of everything it is in. Whether it is out.
    fn push(&mut self, at: usize, solids: &[Solid]) -> bool {
        let Self { heroes, bodies, .. } = self;
        let hero = &mut heroes[at];
        for _ in 0..4 {
            let mut clear = true;
            if hero.feet.y <= 0.0 {
                hero.feet.y = 0.0;
                hero.land(None);
            }
            for solid in solids {
                let ends = hero.ends();
                let Some(out) = solid.away_from(hero.feet, ends, hero.wide) else {
                    continue;
                };
                let was_clear = std::mem::replace(&mut clear, false);
                let is_loose = bodies.as_ref().is_some_and(|bodies| bodies.has(solid.id));
                let far = out.length();
                let way = out / far.max(1e-6);
                let beside = out.with_y(0.0);
                // To where the end of it just touches.
                let over = (hero.wide.powi(2) - beside.length_squared())
                    .max(0.0)
                    .sqrt();
                if far < 1e-4 {
                    // It is inside, as when a thing appears there. The top is out.
                    hero.feet.y += hero.tall * 0.05;
                    hero.speed.y = hero.speed.y.max(0.0);
                } else if way.y > LEVEL {
                    hero.feet.y += over - out.y;
                    if let Some(bodies) = bodies {
                        bodies.land(solid.id, hero.feet, -hero.speed.y);
                    }
                    hero.land(Some(solid.clone()));
                } else if way.y < -LEVEL && is_loose {
                    // That moves, and the player doesn't have to.
                    clear = was_clear;
                    let up = hero.speed.y;
                    let bodies = bodies.as_mut();
                    let at = hero.feet + Vec3::Y * hero.tall;
                    let left = bodies.and_then(|b| b.shove(solid.id, at, Vec3::Y, up));
                    hero.speed.y = left.unwrap_or(up).min(up);
                } else if way.y < -LEVEL {
                    hero.feet.y -= over + out.y;
                    hero.speed.y = hero.speed.y.min(0.0);
                } else {
                    let flat = beside.normalize_or_zero();
                    hero.feet += flat * (hero.wide - far) / flat.dot(way).max(0.1);
                    let speed = -hero.speed.dot(flat);
                    let bodies = bodies.as_mut();
                    // What gives way only slows it down.
                    let left = bodies.and_then(|bodies| {
                        let level = solid.at.y.clamp(ends[0], ends[1].max(ends[0]));
                        let at = solid.nearest(hero.feet.with_y(level));
                        bodies.shove(solid.id, at, -flat, speed)
                    });
                    hero.speed += flat * (speed - left.unwrap_or(0.0)).max(0.0);
                }
            }
            if clear {
                return true;
            }
        }
        false
    }

    /// Put the player's objects where it is.
    fn pose(&mut self, at: usize) {
        let has_punch = match (&self.heroes[at].cast, &self.heroes[at].limbs) {
            (Some(cast), _) => cast.can_strike(),
            (None, limbs) => limbs.as_ref().is_some_and(Limbs::can_punch),
        };
        let (tilt, ahead) = self.heroes[at].fists.lunge(has_punch);
        let hero = &self.heroes[at];
        let flinches = hero.cast.as_ref().is_some_and(Cast::performs);
        let tilt = match hero.health {
            Health::Reels(left) if !flinches => tilt - fighter::reels(left),
            _ => tilt,
        };
        let is_shown = |word| hero.cast.as_ref().is_some_and(|cast| cast.knows(word));
        let swing = hero.fists.swing().filter(|(word, _)| !is_shown(word));
        let spins = swing.map_or(0.0, enemies::spins);
        let turn = Quat::from_rotation_y(hero.facing + spins);
        let on = Place {
            at: self.stands(at) + turn * Vec3::Z * ahead * self.heroes[at].tall,
            turn: turn * Quat::from_rotation_x(tilt),
        };
        let rising = self.heroes[at].rising.as_ref();
        let up = rising.map_or(1.0, |rising| smooth(rising.passed / RISE));
        let Some(cast) = &self.heroes[at].cast else {
            let root = rising.map_or(self.heroes[at].root, |rising| {
                rising.root.mix(self.heroes[at].root, up)
            });
            let place = on.on(root.at, root.turn);
            let root = self
                .stage
                .objects
                .iter_mut()
                .find(|o| o.id == self.heroes[at].player);
            if let Some(root) = root {
                root.position = Track::new(place.at);
                root.rotation = Track::new(degrees_near(place.turn, Vec3::ZERO));
            }
            if let Some(limbs) = &self.heroes[at].limbs {
                limbs.show(
                    &mut self.stage.objects,
                    self.heroes[at].fists.swing(),
                    self.heroes[at].guards,
                );
            }
            return;
        };
        let mut pose = cast.pose();
        if let Some(swing) = self.heroes[at].fists.swing() {
            cast.strike(&mut pose, swing);
        }
        if let Some(lay) = rising.and_then(|rising| rising.pose.as_ref()) {
            pose = cast.mix(lay, &pose, up);
        }
        let root = on.on(pose[0].at, pose[0].turn);
        (pose[0].at, pose[0].turn) = (root.at, root.turn);
        for object in &mut self.stage.objects {
            if let Some(bone) = cast.bone(object.id) {
                let limb = pose[bone];
                object.position = Track::new(limb.at);
                object.rotation = Track::new(degrees_near(limb.turn, Vec3::ZERO));
                object.scale = Track::new(limb.size.max(Vec3::splat(SMALLEST)));
            }
        }
        cast.show_face(&mut self.stage, self.heroes[at].fists.swing());
    }
}

/// How far a shape goes from its middle along each axis of the scene.
pub(super) fn reach(cube: &Cube) -> Vec3 {
    Solid::new(ObjectId(0), cube).reach()
}

/// How high the camera looks, in heights.
const EYES: f32 = 0.75;

/// The same turn, at most half way round.
fn wrap(turn: f32) -> f32 {
    let whole = std::f32::consts::TAU;
    turn - (turn / whole).round() * whole
}

/// Casts a ray against scene static solids and the implicit `y = 0` floor plane,
/// returning the nearest hit distance strictly within `max_dist`.
fn raycast_solids(solids: &[Solid], origin: Vec3, dir: Vec3, max_dist: f32) -> Option<f32> {
    if !max_dist.is_finite() || max_dist <= 0.0 {
        return None;
    }
    let dir = dir.normalize_or_zero();
    if dir.length_squared() < 1e-6 {
        return None;
    }
    let mut nearest: Option<f32> = None;
    if dir.y < -1e-5 && origin.y > 0.0 {
        let floor_hit = -origin.y / dir.y;
        if floor_hit >= 0.0 && floor_hit < max_dist {
            nearest = Some(floor_hit);
        }
    }
    for solid in solids {
        let limit = nearest.unwrap_or(max_dist);
        if let Some(hit) = solid.meets(origin, dir, limit) {
            if hit >= 0.0 && nearest.is_none_or(|best| hit < best) {
                nearest = Some(hit);
            }
        }
    }
    nearest
}

/// Returns `true` when no static solid obstructs the segment from `from` to `to`.
fn has_line_of_sight(solids: &[Solid], from: Vec3, to: Vec3) -> bool {
    let delta = to - from;
    let dist = delta.length();
    if !dist.is_finite() || dist <= 1e-4 {
        return true;
    }
    // Leave a small margin at the target anchor so surface-mounted interactables
    // do not self-occlude against the solid they rest on.
    let probe_dist = (dist - 0.05).max(0.0);
    if probe_dist <= 1e-4 {
        return true;
    }
    let dir = delta / dist;
    raycast_solids(solids, from, dir, probe_dist).is_none()
}

/// Identifies head, neck, and hair objects or bones belonging to the local player
/// that should be collapsed in first-person mode to prevent near-plane clipping.
fn is_local_head_part(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    let tail = lower
        .rsplit([':', '/', '.', ' '])
        .next()
        .unwrap_or(lower.as_str());
    tail == "head"
        || tail.starts_with("head_")
        || tail.starts_with("headtop")
        || tail == "neck"
        || tail.starts_with("neck_")
        || tail.starts_with("necktwist")
        || tail.ends_with("_head")
        || tail.ends_with("_neck")
        || tail.starts_with("hair")
        || tail.contains("_hair")
}

#[cfg(test)]
mod presentation_integration_tests {
    use super::*;
    use crate::Project;

    fn make_hero_with_head(walls: &[(Vec3, Vec3)]) -> (Project, [ObjectId; 4]) {
        let mut project = Project::default();
        let body = project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        let mut neck_obj = Object::cube("Neck", Color::WHITE).at(Vec3::new(0.0, 0.55, 0.0));
        neck_obj.scale = Track::new(Vec3::splat(0.2));
        let neck = project.add(neck_obj).unwrap();
        project
            .edit(Edit::Attach {
                id: neck,
                to: Some(body),
                frame: 0,
            })
            .unwrap();

        let mut head_obj = Object::cube("Head", Color::WHITE).at(Vec3::new(0.0, 0.80, 0.0));
        head_obj.scale = Track::new(Vec3::splat(0.35));
        let head = project.add(head_obj).unwrap();
        project
            .edit(Edit::Attach {
                id: head,
                to: Some(neck),
                frame: 0,
            })
            .unwrap();

        let mut hair_obj = Object::cube("HairFront", Color::WHITE).at(Vec3::new(0.0, 0.98, 0.0));
        hair_obj.scale = Track::new(Vec3::splat(0.38));
        let hair = project.add(hair_obj).unwrap();
        project
            .edit(Edit::Attach {
                id: hair,
                to: Some(head),
                frame: 0,
            })
            .unwrap();

        for (at, size) in walls {
            let mut wall = Object::cube("Wall", Color::WHITE).at(*at);
            wall.scale = Track::new(*size);
            project.add(wall).unwrap();
        }
        (project, [body, neck, head, hair])
    }

    #[test]
    fn play_default_behavior_untouched_without_presentation_rig() {
        let mut project = Project::default();
        project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        let mut play = Play::new(project.document(), None, 0.0).unwrap();

        assert_eq!(play.perspective(), None);
        assert_eq!(play.camera_rig_output(), None);
        assert!(play.interaction_prompt().is_none());

        let start = play.feet();
        let ahead = Controls {
            go: Vec2::Y,
            ..Controls::default()
        };
        for _ in 0..30 {
            play.step(Duration::from_secs_f32(1.0 / 60.0), ahead);
        }
        assert!(play.feet().distance(start) > 0.2);
        assert_eq!(play.perspective(), None);
        assert_eq!(play.camera_rig_output(), None);
    }

    #[test]
    fn set_perspective_cycle_smooth_transitions_and_head_hiding() {
        let (project, _ids) = make_hero_with_head(&[]);
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        let initial_yaw = play.camera().yaw;
        let initial_pitch = play.camera().pitch;

        // First call initializes rig synced to current camera angles.
        play.set_perspective(PerspectivePreset::third_person());
        assert_eq!(play.perspective(), Some(PerspectiveMode::ThirdPerson));
        let tp_out = play.camera_rig_output().expect("rig output populated");
        assert!(wrap(tp_out.camera.yaw - initial_yaw).abs() < 1e-4);
        assert!((tp_out.camera.pitch - initial_pitch).abs() < 1e-4);
        assert!(!tp_out.hide_local_head);

        let tp_scene = play.scene();
        assert!(tp_scene.cubes[0].scale.length() > 0.1);
        assert!(tp_scene.cubes[1].scale.length() > 0.1);
        assert!(tp_scene.cubes[2].scale.length() > 0.1);
        assert!(tp_scene.cubes[3].scale.length() > 0.1);

        // Cycle ThirdPerson -> OverShoulder -> FirstPerson -> ThirdPerson.
        assert_eq!(play.cycle_perspective(), PerspectiveMode::OverShoulder);
        assert_eq!(play.perspective(), Some(PerspectiveMode::OverShoulder));

        assert_eq!(play.cycle_perspective(), PerspectiveMode::FirstPerson);
        assert_eq!(play.perspective(), Some(PerspectiveMode::FirstPerson));

        // Mid-transition frame shows smooth blending (neither snapped nor stuck).
        play.step_presentation(
            Duration::from_secs_f32(0.05),
            Controls::default(),
            Vec2::ZERO,
            false,
            false,
        );
        let mid = play.camera_rig_output().unwrap();
        assert!(mid.fp_weight > 0.1 && mid.fp_weight < 0.95);

        // Settle into FirstPerson.
        for _ in 0..90 {
            play.step_presentation(
                Duration::from_secs_f32(1.0 / 60.0),
                Controls::default(),
                Vec2::ZERO,
                false,
                false,
            );
        }
        let fp_out = play.camera_rig_output().unwrap();
        assert!((fp_out.fp_weight - 1.0).abs() < 1e-2);
        assert!(fp_out.hide_local_head);
        assert!((play.camera().fov_y - 72.0_f32.to_radians()).abs() < 1e-2);

        // First-person scene collapses Neck, Head, and HairFront cubes, leaving Hero body intact.
        let fp_scene = play.scene();
        assert!(fp_scene.cubes[0].scale.length() > 0.1);
        assert_eq!(fp_scene.cubes[1].scale, Vec3::ZERO);
        assert_eq!(fp_scene.cubes[2].scale, Vec3::ZERO);
        assert_eq!(fp_scene.cubes[3].scale, Vec3::ZERO);

        // Cycle back to ThirdPerson and settle.
        assert_eq!(play.cycle_perspective(), PerspectiveMode::ThirdPerson);
        for _ in 0..90 {
            play.step_presentation(
                Duration::from_secs_f32(1.0 / 60.0),
                Controls::default(),
                Vec2::ZERO,
                false,
                false,
            );
        }
        let back_tp = play.camera_rig_output().unwrap();
        assert!(!back_tp.hide_local_head);
        assert!(back_tp.fp_weight < 0.05);
        assert!(play.scene().cubes[2].scale.length() > 0.1);
    }

    #[test]
    fn wall_collision_and_reduced_motion_and_traversal_config() {
        // Place a solid wall 1.1m behind the hero (camera arm extends toward -Z when yaw == PI).
        let (project, _) =
            make_hero_with_head(&[(Vec3::new(0.0, 1.0, -1.3), Vec3::new(4.0, 3.0, 0.4))]);
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        play.set_perspective(PerspectivePreset::third_person());

        let custom_traversal = TraversalConfig {
            max_slope_degrees: 38.0,
            max_step_height: 0.4,
            ..TraversalConfig::default()
        };
        play.set_traversal_config(custom_traversal);
        assert_eq!(play.traversal_config(), custom_traversal);

        for _ in 0..30 {
            play.step_presentation(
                Duration::from_secs_f32(1.0 / 60.0),
                Controls::default(),
                Vec2::ZERO,
                false,
                false,
            );
        }
        let pulled = play.camera_rig_output().unwrap();
        let eye_to_feet = pulled.eye.distance(play.feet());
        assert!(
            eye_to_feet < 2.2,
            "expected wall collision to pull camera arm in, got eye distance {eye_to_feet}"
        );

        // Verify reduced motion disables head-bob when walking in FP compared to normal mode.
        let (open_project, _) = make_hero_with_head(&[]);
        let mut play_normal = Play::new(open_project.document(), None, 0.0).unwrap();
        let mut play_rm = Play::new(open_project.document(), None, 0.0).unwrap();
        play_normal.set_perspective(PerspectivePreset::first_person());
        play_rm.set_reduced_motion(true);
        play_rm.set_perspective(PerspectivePreset::first_person());

        // Settle both heroes onto the floor before measuring walk bob.
        for _ in 0..20 {
            play_normal.step_presentation(
                Duration::from_secs_f32(1.0 / 60.0),
                Controls::default(),
                Vec2::ZERO,
                false,
                false,
            );
            play_rm.step_presentation(
                Duration::from_secs_f32(1.0 / 60.0),
                Controls::default(),
                Vec2::ZERO,
                false,
                false,
            );
        }
        let baseline_y = play_rm.camera_rig_output().unwrap().eye.y;
        let walk = Controls {
            go: Vec2::Y,
            run: true,
            ..Controls::default()
        };
        let mut max_normal_drift = 0.0_f32;
        let mut max_rm_drift = 0.0_f32;
        for _ in 0..45 {
            play_normal.step_presentation(
                Duration::from_secs_f32(1.0 / 60.0),
                walk,
                Vec2::ZERO,
                false,
                false,
            );
            play_rm.step_presentation(
                Duration::from_secs_f32(1.0 / 60.0),
                walk,
                Vec2::ZERO,
                false,
                false,
            );
            max_normal_drift = max_normal_drift
                .max((play_normal.camera_rig_output().unwrap().eye.y - baseline_y).abs());
            max_rm_drift =
                max_rm_drift.max((play_rm.camera_rig_output().unwrap().eye.y - baseline_y).abs());
        }
        assert!(
            max_normal_drift > 0.01,
            "expected normal FP walk to produce head-bob, got drift {max_normal_drift}"
        );
        assert!(
            max_rm_drift < 1e-4,
            "reduced motion should eliminate walk bob, got drift {max_rm_drift}"
        );
    }

    #[test]
    fn interactable_focus_and_trigger_instant_hold_and_los() {
        let (project, _) = make_hero_with_head(&[]);
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        play.set_perspective(PerspectivePreset::first_person());
        // Level pitch so eye looks straight along +Z.
        let pitch = play.camera().pitch;
        play.look(0.0, -pitch);
        let eye = play.camera_rig_output().unwrap().eye;
        let forward = play.camera_rig_output().unwrap().forward;

        // Instant tap interactable directly in front of camera.
        play.add_interactable(Interactable {
            id: 1,
            label: "Shrine Gate".to_owned(),
            verb: "Open".to_owned(),
            position: eye + forward * 2.0,
            max_range: 3.5,
            cone_cos: 0.7,
            hold_seconds: 0.0,
            priority: 1,
            enabled: true,
        });

        play.step_presentation(
            Duration::from_secs_f32(1.0 / 60.0),
            Controls::default(),
            Vec2::ZERO,
            false,
            false,
        );
        let prompt = play.interaction_prompt().expect("target focused");
        assert_eq!(prompt.target_id, 1);
        assert!(!prompt.triggered);
        assert_eq!(prompt.hold_progress, 0.0);

        play.step_presentation(
            Duration::from_secs_f32(1.0 / 60.0),
            Controls::default(),
            Vec2::ZERO,
            true,
            true,
        );
        let prompt = play.interaction_prompt().expect("target triggered");
        assert!(prompt.triggered);
        assert!((prompt.hold_progress - 1.0).abs() < 1e-5);

        play.clear_interactables();
        assert!(play.interaction_prompt().is_none());

        // Hold interactable requiring 0.5 seconds.
        play.add_interactable(Interactable {
            id: 2,
            label: "Ancient Chest".to_owned(),
            verb: "Unlock".to_owned(),
            position: eye + forward * 1.8,
            max_range: 3.5,
            cone_cos: 0.7,
            hold_seconds: 0.5,
            priority: 1,
            enabled: true,
        });

        play.step_presentation(
            Duration::from_secs_f32(0.25),
            Controls::default(),
            Vec2::ZERO,
            true,
            true,
        );
        let mid = play.interaction_prompt().expect("hold in progress");
        assert_eq!(mid.target_id, 2);
        assert!(!mid.triggered);
        assert!(mid.hold_progress > 0.4 && mid.hold_progress < 0.6);

        play.step_presentation(
            Duration::from_secs_f32(0.30),
            Controls::default(),
            Vec2::ZERO,
            false,
            true,
        );
        let done = play.interaction_prompt().expect("hold completed");
        assert!(done.triggered);
        assert!((done.hold_progress - 1.0).abs() < 1e-5);

        // Intervening solid wall blocks line-of-sight.
        let (blocked_project, _) =
            make_hero_with_head(&[(Vec3::new(0.0, 1.0, 1.0), Vec3::new(4.0, 3.0, 0.3))]);
        let mut blocked_play = Play::new(blocked_project.document(), None, 0.0).unwrap();
        blocked_play.set_perspective(PerspectivePreset::first_person());
        let p = blocked_play.camera().pitch;
        blocked_play.look(0.0, -p);
        let b_eye = blocked_play.camera_rig_output().unwrap().eye;
        let b_fwd = blocked_play.camera_rig_output().unwrap().forward;
        blocked_play.add_interactable(Interactable {
            id: 3,
            label: "Behind Wall".to_owned(),
            verb: "Inspect".to_owned(),
            position: b_eye + b_fwd * 2.5,
            max_range: 4.0,
            cone_cos: 0.5,
            hold_seconds: 0.0,
            priority: 0,
            enabled: true,
        });
        blocked_play.step_presentation(
            Duration::from_secs_f32(1.0 / 60.0),
            Controls::default(),
            Vec2::ZERO,
            false,
            false,
        );
        assert!(blocked_play.interaction_prompt().is_none());
    }

    #[test]
    fn camera_relative_layers_reflect_strafe_and_aim_in_fp_and_over_shoulder() {
        for preset in [
            PerspectivePreset::over_shoulder(),
            PerspectivePreset::first_person(),
        ] {
            let (project, _) = make_hero_with_head(&[]);
            let mut play = Play::new(project.document(), None, 0.0).unwrap();
            play.set_perspective(preset);
            // Level pitch, then tilt camera upward slightly.
            let initial_pitch = play.camera().pitch;
            play.look(0.0, -initial_pitch);

            let strafe_right = Controls {
                go: Vec2::X,
                run: true,
                ..Controls::default()
            };
            // Apply an upward look pitch delta on the first step, then strafe right.
            play.step_presentation(
                Duration::from_secs_f32(1.0 / 60.0),
                strafe_right,
                Vec2::new(0.0, -0.35),
                false,
                false,
            );
            for _ in 0..25 {
                play.step_presentation(
                    Duration::from_secs_f32(1.0 / 60.0),
                    strafe_right,
                    Vec2::ZERO,
                    false,
                    false,
                );
            }

            let layers = play.camera_relative_layers();
            assert!(
                layers.strafe_weight > 0.5,
                "expected positive right strafe weight in {:?}, got {:?}",
                preset.mode,
                layers
            );
            assert!(
                layers.forward_weight.abs() < 0.2,
                "expected near-zero forward weight while strafing in {:?}, got {:?}",
                preset.mode,
                layers
            );
            assert!(
                layers.upper_body_aim_pitch > 0.2,
                "expected upward aim pitch in {:?}, got {:?}",
                preset.mode,
                layers
            );
            if preset.mode == PerspectiveMode::FirstPerson {
                assert!((layers.fp_viewmodel_weight - 1.0).abs() < 1e-3);
                assert!(layers.tp_fullbody_weight < 1e-3);
                assert!(layers.hide_head_bone);
            } else {
                assert!(layers.fp_viewmodel_weight < 1e-3);
                assert!((layers.tp_fullbody_weight - 1.0).abs() < 1e-3);
                assert!(!layers.hide_head_bone);
            }
        }
    }
}
