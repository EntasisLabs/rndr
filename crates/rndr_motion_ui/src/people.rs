//! Making someone: their body, face, hair and clothes with sliders, and their bones,
//! weights and materials by hand.

use std::path::Path;
use std::sync::Arc;

use rndr_character::{
    Beard, Bone, BoneId, Brush, Build, Character, Cut, Finish, Garment, Hair, Maps, Paint, Person,
    Picture, Style, Worn,
};
use rndr_core::{Color, FileDialog, Wake};
use rndr_kit::{PointerButton, PointerEvent, PointerKind};
use rndr_motion::glam::Vec3;
use rndr_motion::{Edit, Model, ObjectId, OrbitCamera, Project, Scene3d, View};

use crate::editor::{Act, Editor, Wanted};
use crate::game::ORBIT;
use making::{Made, Making};

mod making;
mod screen;

/// How near to a bone a press counts as on it, in points.
const NEAR: f32 = 12.0;
/// How large and how strong the brush can be.
const RADIUS: [f32; 2] = [0.01, 0.4];
/// How far from where it hangs a new bone is, in metres.
const NEW_BONE: f32 = 0.12;

/// A part of the screen where someone is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonTab {
    /// How they are built, and their skin.
    Body,
    /// Their face.
    Face,
    /// Their hair and beard.
    Hair,
    /// What they wear.
    Clothes,
    /// The bones, when they are changed by hand.
    Bones,
    /// Which bone moves which part of the skin.
    Weights,
    /// What each part is made of.
    Materials,
}

impl PersonTab {
    const LIST: [(Self, &'static str); 4] = [
        (Self::Body, "Body"),
        (Self::Face, "Face"),
        (Self::Hair, "Hair"),
        (Self::Clothes, "Clothes"),
    ];
    const HAND: [(Self, &'static str); 3] = [
        (Self::Bones, "Bones"),
        (Self::Weights, "Weights"),
        (Self::Materials, "Materials"),
    ];

    fn is_by_hand(self) -> bool {
        Self::HAND.iter().any(|(tab, _)| *tab == self)
    }

    /// Whether it is about the head.
    fn is_head(self) -> bool {
        matches!(self, Self::Face | Self::Hair)
    }
}

/// Something about a person that has a slider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PersonNumber {
    /// [`Build::man`].
    Man,
    /// [`Build::age`].
    Age,
    /// [`Build::tall`].
    Tall,
    /// [`Build::muscle`].
    Muscle,
    /// [`Build::weight`].
    Weight,
    /// [`Build::ideal`].
    Ideal,
    /// One of [`Build::looks`].
    Looks(usize),
    /// One of [`Build::details`], by its name.
    Detail(&'static str),
    /// How long the sleeves of what is picked are.
    Sleeves,
    /// How long what is picked is.
    Length,
    /// How loose what is picked is.
    Loose,
    /// [`Person::fringe`].
    Fringe,
    /// [`Person::locks`].
    Locks,
    /// [`Complexion::freckles`].
    ///
    /// [`Complexion::freckles`]: rndr_character::Complexion::freckles
    Freckles,
    /// How red the cheeks are.
    Blush,
    /// How dark the line around the eyes is.
    Liner,
    /// How much lipstick there is.
    Lipstick,
    /// How large the brush is.
    BrushSize,
    /// How strong the brush is.
    BrushStrength,
}

/// Something that has a colour of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonPart {
    /// Their skin.
    Skin,
    /// Their eyes, which only have a colour.
    Eyes,
    /// What is on their lips, which only has a colour.
    Lips,
    /// Their hair, brows and beard.
    Hair,
    /// Something they wear, by where it is in [`Person::clothes`].
    Clothes(usize),
    /// Something from a file, by where it is in [`Person::worn`].
    Worn(usize),
    /// A material, by where it is in [`Character::materials`].
    Material(usize),
}

/// A picture that a part can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonPicture {
    /// [`Maps::color`].
    Color,
    /// [`Maps::bumps`].
    Bumps,
    /// [`Maps::surface`].
    Surface,
    /// [`Maps::shade`].
    Shade,
    /// [`Maps::glow`].
    Glow,
}

impl PersonPicture {
    const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::Color, "Color", "What is painted on it"),
        (Self::Bumps, "Bumps", "A normal map"),
        (
            Self::Surface,
            "Rough and metal",
            "Rough in green, metal in blue",
        ),
        (Self::Shade, "Folds", "Ambient occlusion, in red"),
        (Self::Glow, "Glow", "Where it glows"),
    ];

    fn of(self, maps: &Maps) -> &Option<Picture> {
        match self {
            Self::Color => &maps.color,
            Self::Bumps => &maps.bumps,
            Self::Surface => &maps.surface,
            Self::Shade => &maps.shade,
            Self::Glow => &maps.glow,
        }
    }

    fn of_mut(self, maps: &mut Maps) -> &mut Option<Picture> {
        match self {
            Self::Color => &mut maps.color,
            Self::Bumps => &mut maps.bumps,
            Self::Surface => &mut maps.surface,
            Self::Shade => &mut maps.shade,
            Self::Glow => &mut maps.glow,
        }
    }
}

/// Everything that can be done while someone is made.
#[derive(Clone, Debug)]
pub enum PersonAct {
    /// Go to another part of the screen.
    Tab(PersonTab),
    /// Show the sliders for another part of the face.
    Group(&'static str),
    /// Show more sliders, or fewer.
    More,
    /// A slider was moved.
    Slide(PersonNumber, f32),
    /// Something got another colour, which may still change.
    Color(PersonPart, Color),
    /// How metallic something is.
    Metal(PersonPart, f32),
    /// How rough something is.
    Rough(PersonPart, f32),
    /// How much is seen through a material.
    SeeThrough(usize, f32),
    /// The colour of a material's own light.
    Glow(usize, Color),
    /// Whether a material is seen from behind too.
    TwoSided(usize, bool),
    /// Try something else by chance, of what this part of the screen is about.
    Chance,
    /// Be drawn in another way.
    Style(Style),
    /// Have their hair another way.
    Hair(Option<Hair>),
    /// Have another beard.
    Beard(Option<Beard>),
    /// Put something on. What can't be worn with it comes off.
    Wear(Cut),
    /// Ask for a file of something to put on.
    WearFile,
    /// Pick a part, to change what it is made of.
    Pick(PersonPart),
    /// Take what is picked off.
    TakeOff,
    /// Whether the skin under what is picked is left out.
    HidesSkin(bool),
    /// Have what is picked look as its file has it.
    AsItWas,
    /// Show the pictures of what is picked, or hide them.
    Pictures,
    /// Ask for a picture.
    Picture(PersonPart, PersonPicture),
    /// Take a picture away.
    NoPicture(PersonPart, PersonPicture),
    /// Go on by hand, with bones, weights and materials in place of sliders.
    ByHand,
    /// Pick a bone, or attach the one that is picked to it when that was asked for.
    Bone(BoneId),
    /// Call the bone something else.
    BoneName(String),
    /// Move the bone along one axis.
    BoneTo(usize, f32),
    /// Attach the bone to the next one that is picked.
    AttachBone,
    /// Add a bone that hangs from the one that is picked.
    AddBone,
    /// Take the bone out.
    RemoveBone,
    /// Have the skin go with the bones that are near it.
    Bind,
    /// Change what the brush does.
    Brush(Paint),
    /// The pointer in the view.
    View(PointerEvent),
    /// See them do something, or stand still.
    Move(Option<String>),
    /// Call them something else.
    Name(String),
    /// Ask where to put a file of them.
    SaveFile,
    /// Go back without what was changed. It asks first when there is something.
    Leave,
    /// Don't go back after all.
    Stay,
    /// Go back with them.
    Done,
}

/// What the pointer has hold of.
#[derive(Clone, Copy, Debug)]
enum Hold {
    Turn,
    Slide,
    /// The bone, with how far away it is.
    Bone(f32),
    Brush,
}

/// What is seen, and how it stands in the scene.
struct Stage {
    model: Arc<Model>,
    project: Project,
    root: ObjectId,
    /// From where the bones are to the scene.
    off: Vec3,
    /// The version that it is of.
    version: u64,
}

impl Stage {
    fn new(model: Arc<Model>, version: u64, made: &Made) -> Result<Self, String> {
        let mut project = Project::default();
        let root = project
            .add_model(Arc::clone(&model), "Someone", Vec3::ZERO)
            .map_err(|e| e.to_string())?;
        let mut off = Vec3::ZERO;
        if let Made::Hand(character) = made {
            let document = project.document();
            // The first one is called as they are.
            let objects = document.objects().iter().skip(1);
            let found = objects.filter_map(|o| Some((o.id(), character.rig.find(&o.name)?)));
            let first = character.rig.bones().find(|(_, b)| b.parent().is_none());
            let first = first.map(|(id, _)| (root, id));
            let known = found.chain(first).next();
            let places = known.and_then(|(object, bone)| {
                let seen = document.placed(object, 0.0)?.joint;
                Some(seen - character.rig.bone(bone)?.at)
            });
            off = places.unwrap_or_default();
        }
        Ok(Self {
            model,
            project,
            root,
            off,
            version,
        })
    }

    /// Have them do `what` again and again.
    fn play(&mut self, what: &str) {
        let document = self.project.document();
        let clips = document.clips(self.root);
        let clip = clips.iter().position(|(name, _)| *name == what);
        let Some((clip, seconds)) = clip.map(|clip| (clip, clips[clip].1)) else {
            return;
        };
        let last = (seconds * document.fps() as f32).round().max(1.0) as u32;
        // When that can't be, they stand still.
        let _ = self.project.edit(Edit::All(vec![
            Edit::SetLastFrame(last),
            Edit::Perform {
                id: self.root,
                clip,
                frame: 0,
                repeat: false,
            },
        ]));
    }
}

/// Someone who is being made.
pub(crate) struct Someone {
    pub name: String,
    made: Made,
    /// Before what is being done now.
    was: Option<Made>,
    undo: Vec<Made>,
    redo: Vec<Made>,
    tab: PersonTab,
    group: &'static str,
    more: bool,
    pictures: bool,
    picked: Option<PersonPart>,
    bone: Option<BoneId>,
    attaching: bool,
    brush: Brush,
    hold: Option<Hold>,
    last: [f32; 2],
    /// Where the pointer is over them, for the brush.
    over: Option<Vec3>,
    camera: OrbitCamera,
    /// Nobody moved the camera yet.
    fits: bool,
    /// What they do.
    does: Option<String>,
    frame: f32,
    version: u64,
    making: Making,
    stage: Option<Stage>,
    trouble: Option<String>,
    /// The version that `trouble` is about.
    failed: Option<u64>,
    /// Who is changed. Without one, it is someone new.
    of: Option<ObjectId>,
    renamed: bool,
    leaving: bool,
}

impl Someone {
    fn new(name: &str, made: Made, of: Option<ObjectId>) -> Self {
        let tab = match made {
            Made::Person(_) => PersonTab::Body,
            Made::Hand(_) => PersonTab::Materials,
        };
        let mut someone = Self {
            name: name.into(),
            made,
            was: None,
            undo: Vec::new(),
            redo: Vec::new(),
            tab,
            group: "Head",
            more: false,
            pictures: false,
            picked: None,
            bone: None,
            attaching: false,
            brush: Brush {
                paint: Paint::More,
                at: Vec3::ZERO,
                radius: RADIUS[1] * 0.2,
                strength: 0.35,
            },
            hold: None,
            last: [0.0; 2],
            over: None,
            camera: OrbitCamera {
                yaw: 0.45,
                pitch: 0.08,
                ..OrbitCamera::default()
            },
            fits: true,
            does: None,
            frame: 0.0,
            version: 0,
            making: Making::default(),
            stage: None,
            trouble: None,
            failed: None,
            of,
            renamed: false,
            leaving: false,
        };
        someone.open_tab(tab);
        someone
    }

    pub fn is_changed(&self) -> bool {
        self.renamed || !self.undo.is_empty() || self.was.is_some()
    }

    fn person(&self) -> Option<&Person> {
        match &self.made {
            Made::Person(person) => Some(person),
            Made::Hand(_) => None,
        }
    }

    fn character(&self) -> Option<&Character> {
        match &self.made {
            Made::Person(_) => None,
            Made::Hand(character) => Some(character),
        }
    }

    fn picked_bone(&self) -> Option<(BoneId, &Bone)> {
        let id = self.bone?;
        Some((id, self.character()?.rig.bone(id)?))
    }

    /// Whose weights are shown.
    fn heat(&self) -> Option<BoneId> {
        self.bone.filter(|_| self.tab == PersonTab::Weights)
    }

    /// What is done from here on is one step to undo.
    fn begin(&mut self) {
        self.was.get_or_insert_with(|| self.made.clone());
    }

    fn change_person(&mut self, change: impl FnOnce(&mut Person)) {
        self.begin();
        if let Made::Person(person) = &mut self.made {
            change(person);
        }
        self.version += 1;
    }

    fn change_character<T>(&mut self, change: impl FnOnce(&mut Character) -> T) -> Option<T> {
        self.begin();
        self.version += 1;
        match &mut self.made {
            Made::Person(_) => None,
            Made::Hand(character) => Some(change(Arc::make_mut(character))),
        }
    }

    /// What was being done is done.
    fn let_go(&mut self) {
        self.hold = None;
        if let Some(was) = self.was.take() {
            self.undo.push(was);
            self.redo.clear();
        }
    }

    /// Forget what was being done.
    fn give_up(&mut self) {
        self.hold = None;
        if let Some(was) = self.was.take() {
            self.made = was;
            self.version += 1;
            self.keep_real();
        }
    }

    fn step(&mut self, back: bool) {
        if self.was.is_some() {
            return self.give_up();
        }
        let (from, to) = match back {
            true => (&mut self.undo, &mut self.redo),
            false => (&mut self.redo, &mut self.undo),
        };
        if let Some(made) = from.pop() {
            to.push(std::mem::replace(&mut self.made, made));
            self.version += 1;
            self.keep_real();
        }
    }

    /// Undo can take away what is picked, and the way it is made.
    fn keep_real(&mut self) {
        let by_hand = matches!(self.made, Made::Hand(_));
        if self.tab.is_by_hand() != by_hand {
            let tab = if by_hand {
                PersonTab::Bones
            } else {
                PersonTab::Body
            };
            self.open_tab(tab);
        }
        let has = self.picked.is_some_and(|part| self.finish(part).is_some());
        if !has {
            self.picked = None;
        }
        if self.picked_bone().is_none() {
            self.bone = None;
            self.attaching = false;
        }
        self.pick_something();
    }

    fn open_tab(&mut self, tab: PersonTab) {
        let moved = self.tab.is_head() != tab.is_head();
        let heat = self.heat();
        self.tab = tab;
        self.over = None;
        self.attaching = false;
        self.picked = None;
        self.pick_something();
        if self.heat() != heat {
            self.version += 1;
        }
        // Bones are pulled where they rest.
        if matches!(tab, PersonTab::Bones | PersonTab::Weights) {
            self.does = None;
            self.pose();
        }
        if moved {
            self.fits = true;
            self.fit();
        }
    }

    /// There is always something to change at the right.
    fn pick_something(&mut self) {
        if self.picked.is_none() {
            self.picked = match (&self.made, self.tab) {
                (_, PersonTab::Body) => Some(PersonPart::Skin),
                (_, PersonTab::Face) if self.group == screen::MAKE_UP => Some(PersonPart::Lips),
                (_, PersonTab::Face) => Some(PersonPart::Eyes),
                (_, PersonTab::Hair) => Some(PersonPart::Hair),
                (Made::Person(person), PersonTab::Clothes) if !person.clothes.is_empty() => {
                    Some(PersonPart::Clothes(0))
                }
                (Made::Person(person), PersonTab::Clothes) if !person.worn.is_empty() => {
                    Some(PersonPart::Worn(0))
                }
                (Made::Hand(own), PersonTab::Materials) if !own.materials.is_empty() => {
                    Some(PersonPart::Material(0))
                }
                _ => None,
            };
        }
        if self.bone.is_none() {
            let first = self.character().and_then(|own| own.rig.bones().next());
            self.bone = first.map(|(id, _)| id);
        }
    }

    /// Look at all of them, or only at their head.
    fn fit(&mut self) {
        let Some(stage) = self.stage.as_ref().filter(|_| self.fits) else {
            return;
        };
        let size = stage.model.size();
        let tall = size.y.max(0.05);
        if self.tab.is_head() {
            self.camera.target = Vec3::Y * tall * 0.9;
            self.camera.distance = tall * 0.58;
        } else {
            self.camera.target = Vec3::Y * tall * 0.5;
            self.camera.distance = tall.max(size.x * 0.8) * 1.65;
        }
    }

    /// Have them do what was asked for.
    fn pose(&mut self) {
        self.frame = 0.0;
        let does = self.does.clone();
        let Some(stage) = &mut self.stage else {
            return;
        };
        let model = Arc::clone(&stage.model);
        // From the start, so that nothing of the last one is left.
        if let Ok(fresh) = Stage::new(model, stage.version, &self.made) {
            *stage = fresh;
        }
        if let Some(does) = does {
            stage.play(&does);
        }
    }

    /// Whether there is something to do before the next frame.
    pub fn has_news(&self) -> bool {
        self.does.is_some() || self.making.is_busy() || self.is_behind()
    }

    /// Whether what is seen isn't what there is.
    fn is_behind(&self) -> bool {
        let seen = self.stage.as_ref().map(|stage| stage.version);
        seen != Some(self.version) && self.failed != Some(self.version)
    }

    /// Show what was made, and start on what changed since.
    fn follow(&mut self, wake: &Arc<dyn Wake>, waits: bool) {
        self.take();
        if self.is_behind() {
            let heat = self.heat();
            self.making
                .start(self.version, &self.made, heat, Arc::clone(wake));
        }
        if waits {
            self.making.wait();
            self.take();
        }
    }

    fn take(&mut self) {
        if let Some((version, result)) = self.making.take() {
            let stage = result
                .and_then(|model| Stage::new(Arc::new(model), version, &self.made))
                .map_err(|error| self.trouble = Some(format!("Can't show that: {error}")));
            match stage {
                Ok(mut stage) => {
                    if let Some(does) = &self.does {
                        stage.play(does);
                    }
                    self.stage = Some(stage);
                    self.trouble = None;
                    self.failed = None;
                    self.fit();
                }
                Err(()) => self.failed = Some(version),
            }
        }
    }

    fn advance(&mut self, seconds: f32) {
        if let Some(stage) = self.stage.as_ref().filter(|_| self.does.is_some()) {
            let document = stage.project.document();
            let last = document.last_frame() as f32;
            self.frame = (self.frame + seconds * document.fps() as f32) % last;
        }
    }

    pub fn scene(&self) -> Scene3d {
        match &self.stage {
            Some(stage) => {
                let document = stage.project.document();
                document.scene(self.frame, self.camera)
            }
            None => Project::default().document().scene(0.0, self.camera),
        }
    }

    /// What they can do.
    fn moves(&self) -> Vec<String> {
        let clips = self
            .stage
            .as_ref()
            .map(|stage| stage.project.document().clips(stage.root));
        let clips = clips.into_iter().flatten();
        clips.map(|(name, _)| name.to_owned()).collect()
    }

    /// The colour of a part, how metallic and how rough it is.
    fn finish(&self, part: PersonPart) -> Option<Finish> {
        match (&self.made, part) {
            (Made::Person(person), PersonPart::Skin) => Some(person.skin),
            (Made::Person(person), PersonPart::Hair) => Some(person.hair_color),
            (Made::Person(person), PersonPart::Eyes) => Some(Finish {
                color: person.eyes,
                ..person.skin
            }),
            (Made::Person(person), PersonPart::Lips) => {
                let [r, g, b] = person.complexion.lip_color;
                Some(Finish::new(r, g, b, 0.0, 0.5))
            }
            (Made::Person(person), PersonPart::Clothes(at)) => {
                person.clothes.get(at).map(|garment| garment.finish)
            }
            (Made::Person(person), PersonPart::Worn(at)) => {
                let worn = person.worn.get(at)?;
                Some(worn.finish.unwrap_or(PLAIN))
            }
            (Made::Hand(own), PersonPart::Material(at)) => {
                let material = own.materials.get(at)?;
                Some(Finish {
                    color: material.color,
                    metallic: material.metallic,
                    roughness: material.roughness,
                })
            }
            _ => None,
        }
    }

    fn set_finish(&mut self, part: PersonPart, change: impl FnOnce(&mut Finish)) {
        let Some(mut finish) = self.finish(part) else {
            return;
        };
        change(&mut finish);
        self.begin();
        self.version += 1;
        match (&mut self.made, part) {
            (Made::Person(person), PersonPart::Skin) => person.skin = finish,
            (Made::Person(person), PersonPart::Hair) => person.hair_color = finish,
            (Made::Person(person), PersonPart::Eyes) => person.eyes = finish.color,
            (Made::Person(person), PersonPart::Lips) => {
                let Color { r, g, b, .. } = finish.color;
                let look = &mut person.complexion;
                look.lip_color = [r, g, b];
                // A colour that nobody would see isn't what was asked for.
                if look.lipstick == 0.0 {
                    look.lipstick = 0.8;
                }
            }
            (Made::Person(person), PersonPart::Clothes(at)) => person.clothes[at].finish = finish,
            (Made::Person(person), PersonPart::Worn(at)) => person.worn[at].finish = Some(finish),
            (Made::Hand(own), PersonPart::Material(at)) => {
                let material = &mut Arc::make_mut(own).materials[at];
                let a = material.color.a;
                material.color = Color { a, ..finish.color };
                material.metallic = finish.metallic;
                material.roughness = finish.roughness;
            }
            _ => {}
        }
    }

    fn maps(&self, part: PersonPart) -> Option<&Maps> {
        match (&self.made, part) {
            (Made::Person(person), PersonPart::Skin) => Some(&person.skin_maps),
            (Made::Person(person), PersonPart::Clothes(at)) => {
                person.clothes.get(at).map(|garment| &garment.maps)
            }
            (Made::Hand(own), PersonPart::Material(at)) => own.materials.get(at).map(|m| &m.maps),
            _ => None,
        }
    }

    fn set_picture(&mut self, part: PersonPart, which: PersonPicture, to: Option<Picture>) {
        if self.maps(part).is_none() {
            return;
        }
        self.begin();
        self.version += 1;
        let maps = match (&mut self.made, part) {
            (Made::Person(person), PersonPart::Clothes(at)) => &mut person.clothes[at].maps,
            (Made::Person(person), _) => &mut person.skin_maps,
            (Made::Hand(own), PersonPart::Material(at)) => {
                &mut Arc::make_mut(own).materials[at].maps
            }
            _ => return,
        };
        *which.of_mut(maps) = to;
        self.let_go();
    }

    fn number(&self, which: PersonNumber) -> f32 {
        let build = self.person().map(|person| &person.build);
        let garment = match self.picked {
            Some(PersonPart::Clothes(at)) => self.person().and_then(|p| p.clothes.get(at)),
            _ => None,
        };
        let on = |read: fn(&Person) -> f32| self.person().map_or(0.0, read);
        let of = |read: fn(&Build) -> f32| build.map_or(0.0, read);
        let worn = |read: fn(&Garment) -> f32| garment.map_or(0.0, read);
        match which {
            PersonNumber::Man => of(|b| b.man),
            PersonNumber::Age => of(|b| b.age),
            PersonNumber::Tall => of(|b| b.tall),
            PersonNumber::Muscle => of(|b| b.muscle),
            PersonNumber::Weight => of(|b| b.weight),
            PersonNumber::Ideal => of(|b| b.ideal),
            PersonNumber::Looks(at) => {
                build.map_or(0.0, |b| b.looks.get(at).copied().unwrap_or(0.0))
            }
            PersonNumber::Detail(name) => build.map_or(0.0, |b| b.detail(name)),
            PersonNumber::Sleeves => worn(|g| g.sleeves),
            PersonNumber::Length => worn(|g| g.length),
            PersonNumber::Loose => worn(|g| g.loose),
            PersonNumber::Fringe => on(|p| p.fringe),
            PersonNumber::Locks => on(|p| p.locks),
            PersonNumber::Freckles => on(|p| p.complexion.freckles),
            PersonNumber::Blush => on(|p| p.complexion.blush),
            PersonNumber::Liner => on(|p| p.complexion.liner),
            PersonNumber::Lipstick => on(|p| p.complexion.lipstick),
            PersonNumber::BrushSize => self.brush.radius,
            PersonNumber::BrushStrength => self.brush.strength,
        }
    }

    fn slide(&mut self, which: PersonNumber, to: f32) {
        match which {
            PersonNumber::BrushSize => return self.brush.radius = to.clamp(RADIUS[0], RADIUS[1]),
            PersonNumber::BrushStrength => return self.brush.strength = to.clamp(0.0, 1.0),
            _ => {}
        }
        let picked = self.picked;
        self.change_person(|person| {
            let build = &mut person.build;
            let garment = match picked {
                Some(PersonPart::Clothes(at)) => person.clothes.get_mut(at),
                _ => None,
            };
            let number = match which {
                PersonNumber::Man => &mut build.man,
                PersonNumber::Age => &mut build.age,
                PersonNumber::Tall => &mut build.tall,
                PersonNumber::Muscle => &mut build.muscle,
                PersonNumber::Weight => &mut build.weight,
                PersonNumber::Ideal => &mut build.ideal,
                PersonNumber::Looks(at) if at < build.looks.len() => &mut build.looks[at],
                PersonNumber::Detail(name) => return build.set(name, to),
                PersonNumber::Fringe => &mut person.fringe,
                PersonNumber::Locks => &mut person.locks,
                PersonNumber::Freckles => &mut person.complexion.freckles,
                PersonNumber::Blush => &mut person.complexion.blush,
                PersonNumber::Liner => &mut person.complexion.liner,
                PersonNumber::Lipstick => &mut person.complexion.lipstick,
                PersonNumber::Sleeves | PersonNumber::Length | PersonNumber::Loose => {
                    let Some(garment) = garment else { return };
                    match which {
                        PersonNumber::Sleeves => &mut garment.sleeves,
                        PersonNumber::Length => &mut garment.length,
                        _ => &mut garment.loose,
                    }
                }
                _ => return,
            };
            *number = to;
        });
    }

    fn wear(&mut self, cut: Cut) {
        let instead: &[Cut] = match cut {
            Cut::Shoes | Cut::Boots => &[Cut::Shoes, Cut::Boots],
            Cut::Trousers | Cut::Skirt => &[Cut::Trousers, Cut::Skirt],
            Cut::Jacket | Cut::Hoodie | Cut::Blazer => &[Cut::Jacket, Cut::Hoodie, Cut::Blazer],
            Cut::Tee | Cut::Shirt | Cut::Turtleneck => &[Cut::Tee, Cut::Shirt, Cut::Turtleneck],
            _ => &[],
        };
        let mut at = 0;
        self.change_person(|person| {
            let is_off = |g: &Garment| g.cut == cut || instead.contains(&g.cut);
            person.clothes.retain(|garment| !is_off(garment));
            person.clothes.push(Garment::new(cut, first_finish(cut)));
            at = person.clothes.len() - 1;
        });
        self.picked = Some(PersonPart::Clothes(at));
        self.let_go();
    }

    fn take_off(&mut self) {
        let picked = self.picked;
        match picked {
            Some(PersonPart::Clothes(at)) => self.change_person(|person| {
                person.clothes.remove(at);
            }),
            Some(PersonPart::Worn(at)) => self.change_person(|person| {
                person.worn.remove(at);
            }),
            _ => return,
        }
        self.let_go();
        self.picked = None;
        self.pick_something();
    }

    /// Something else by chance, of what the screen is about now.
    fn chance(&mut self) {
        let mut dice = Dice::new();
        let tab = self.tab;
        self.change_person(|person| match tab {
            PersonTab::Face => {
                for slider in rndr_character::sliders().filter(|s| s.group != "Body") {
                    // Two dice, so that most of it stays near the middle.
                    let to = (dice.roll() + dice.roll() - 1.0) * 0.7;
                    let to = if slider.least < 0.0 { to } else { 0.0 };
                    person.build.set(slider.name, to);
                }
                person.eyes = dice.pick(&screen::EYES);
                person.complexion.freckles = (dice.roll() * 2.0 - 1.0).max(0.0);
            }
            PersonTab::Hair => {
                person.hair = Some(dice.pick(&Hair::ALL));
                let bearded = person.build.man > 0.6 && dice.roll() < 0.4;
                person.beard = bearded.then(|| dice.pick(&Beard::ALL));
                person.hair_color.color = dice.pick(&screen::HAIR);
                let some = |dice: &mut Dice| if dice.roll() < 0.4 { dice.roll() } else { 0.0 };
                person.fringe = some(&mut dice);
                person.locks = some(&mut dice);
            }
            PersonTab::Clothes => {
                let mut wears = vec![
                    dice.pick(&[Cut::Tank, Cut::Tee, Cut::Shirt, Cut::Turtleneck]),
                    dice.pick(&[Cut::Trousers, Cut::Trousers, Cut::Skirt, Cut::Leggings]),
                    dice.pick(&[Cut::Shoes, Cut::Boots]),
                ];
                if dice.roll() < 0.5 {
                    wears.push(dice.pick(&[Cut::Jacket, Cut::Hoodie, Cut::Blazer]));
                }
                if dice.roll() < 0.25 {
                    wears.push(Cut::Glasses);
                }
                let dress = |cut| {
                    let mut finish = first_finish(cut);
                    if cut != Cut::Glasses {
                        finish.color = dice.pick(&screen::CLOTH);
                    }
                    Garment::new(cut, finish)
                };
                person.clothes = wears.into_iter().map(dress).collect();
            }
            _ => {
                let build = &mut person.build;
                build.man = if dice.roll() < 0.5 { 0.0 } else { 1.0 };
                build.age = 18.0 + dice.roll() * dice.roll() * 60.0;
                build.muscle = 0.2 + dice.roll() * 0.8;
                build.weight = 0.25 + dice.roll() * 0.6;
                build.tall = 1.55 + build.man * 0.1 + dice.roll() * 0.3;
                build.looks = [dice.roll(), dice.roll(), dice.roll()];
                person.skin.color = dice.pick(&screen::SKIN);
                if build.man < 0.5 {
                    person.beard = None;
                }
            }
        });
        self.picked = None;
        self.let_go();
        self.pick_something();
    }

    fn view(&self, size: [f32; 2]) -> View {
        View {
            camera: self.camera,
            size,
        }
    }

    /// Where the bones are in the scene, with what each hangs from.
    fn bones(&self) -> Vec<(BoneId, Vec3, Option<Vec3>)> {
        let (Some(own), Some(stage)) = (self.character(), &self.stage) else {
            return Vec::new();
        };
        let place = |bone: &Bone| bone.at + stage.off;
        let on = |bone: &Bone| own.rig.bone(bone.parent()?).map(place);
        let bones = own.rig.bones();
        bones
            .map(|(id, bone)| (id, place(bone), on(bone)))
            .collect()
    }

    /// The bone under `at`.
    fn bone_at(&self, view: View, at: [f32; 2]) -> Option<(BoneId, Vec3)> {
        let bones = self.bones().into_iter();
        let near = bones.filter_map(|(id, place, _)| {
            let [x, y] = view.project(place)?;
            Some((id, place, (x - at[0]).hypot(y - at[1])))
        });
        // Fingers are close together, and the one that is picked goes first.
        let near = near.map(|(id, place, far)| {
            let less = if self.bone == Some(id) { 4.0 } else { 0.0 };
            (id, place, far - less)
        });
        near.filter(|(_, _, far)| *far < NEAR)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(id, place, _)| (id, place))
    }

    /// The place on their skin under `at`, in the scene.
    fn skin_at(&self, view: View, at: [f32; 2]) -> Option<Vec3> {
        let hit = self.scene().pick(view.share(at), view.aspect())?;
        Some(view.place(at, hit.distance))
    }

    fn paint(&mut self) {
        let (Some(bone), Some(at), Some(stage)) = (self.bone, self.over, &self.stage) else {
            return;
        };
        let brush = Brush {
            at: at - stage.off,
            ..self.brush
        };
        self.change_character(|own| own.rig.paint(&mut own.mesh, bone, brush));
    }

    fn point(&mut self, event: PointerEvent) {
        let view = self.view(event.size);
        let paints = self.tab == PersonTab::Weights && self.does.is_none();
        match event.kind {
            PointerKind::Hover => {
                self.over = paints.then(|| self.skin_at(view, event.at)).flatten();
            }
            PointerKind::Press => {
                self.last = event.at;
                self.over = paints.then(|| self.skin_at(view, event.at)).flatten();
                let bone = (self.tab == PersonTab::Bones)
                    .then(|| self.bone_at(view, event.at))
                    .flatten();
                self.hold = Some(match (event.button, bone) {
                    (PointerButton::Left, Some((id, place))) => {
                        let was = self.bone;
                        self.pick_bone(id);
                        // Only one that was picked before is pulled.
                        match was == Some(id) {
                            true => Hold::Bone(place.distance(self.camera.eye())),
                            false => Hold::Turn,
                        }
                    }
                    (PointerButton::Left, None) if self.over.is_some() => Hold::Brush,
                    (PointerButton::Left, None) => Hold::Turn,
                    _ => Hold::Slide,
                });
                if let Some(Hold::Brush) = self.hold {
                    self.paint();
                }
            }
            PointerKind::Drag => {
                let by = [event.at[0] - self.last[0], event.at[1] - self.last[1]];
                self.last = event.at;
                match self.hold {
                    Some(Hold::Turn) => self.camera.orbit(-by[0] * ORBIT, by[1] * ORBIT),
                    Some(Hold::Slide) => {
                        let high = event.size[1].max(1.0);
                        self.camera.pan(by[0] / high, by[1] / high);
                        self.fits = false;
                    }
                    Some(Hold::Bone(far)) => {
                        let off = self.stage.as_ref().map_or(Vec3::ZERO, |stage| stage.off);
                        let to = view.place(event.at, far) - off;
                        self.move_bone(to);
                    }
                    Some(Hold::Brush) => {
                        self.over = self.skin_at(view, event.at);
                        self.paint();
                    }
                    None => {}
                }
            }
            PointerKind::Release => self.let_go(),
            PointerKind::Scroll([_, y]) => {
                self.camera.zoom((-y * 0.002).exp());
                self.fits = false;
            }
        }
    }

    fn move_bone(&mut self, to: Vec3) {
        let Some(id) = self.bone.filter(|_| to.is_finite()) else {
            return;
        };
        self.change_character(|own| {
            if let Some(bone) = own.rig.bone_mut(id) {
                bone.at = to;
            }
        });
    }

    fn pick_bone(&mut self, id: BoneId) {
        let from = self.bone.filter(|from| self.attaching && *from != id);
        self.attaching = false;
        if let Some(from) = from {
            let done = self.change_character(|own| own.rig.set_parent(from, Some(id)));
            if done != Some(true) {
                self.give_up();
                self.trouble = Some("That one hangs from it".into());
            }
            return self.let_go();
        }
        if self.bone != Some(id) {
            self.bone = Some(id);
            if self.heat().is_some() {
                self.version += 1;
            }
        }
    }

    fn add_bone(&mut self) {
        let on = self.bone;
        let added = self.change_character(|own| {
            let rig = &mut own.rig;
            let bone = rig.bone(on?)?;
            let before = bone.parent().and_then(|id| rig.bone(id));
            let way = before.map_or(Vec3::Y, |before| {
                (bone.at - before.at).normalize_or(Vec3::Y)
            });
            let at = bone.at + way * NEW_BONE;
            let names = (1..).map(|number| format!("Bone {number}"));
            let name = { names }.find(|name| rig.find(name).is_none())?;
            rig.add_bone(name, on, at)
        });
        self.let_go();
        self.bone = added.flatten().or(on);
    }

    fn remove_bone(&mut self) {
        let Some(id) = self.bone else {
            return;
        };
        let next = self.picked_bone().and_then(|(_, bone)| bone.parent());
        let done = self.change_character(|own| own.rig.remove_bone(&mut own.mesh, id));
        if done != Some(true) {
            self.give_up();
            self.trouble = Some("The others hang from this one".into());
            return;
        }
        // Nothing moves it any more.
        self.change_character(|own| {
            for motion in &mut own.motions {
                motion.bones.retain(|track| track.bone != id);
            }
        });
        self.let_go();
        self.bone = next;
        self.pick_something();
    }

    fn by_hand(&mut self) {
        let Some(person) = self.person() else {
            return;
        };
        let character = person.character().by_hand();
        self.begin();
        self.made = Made::Hand(Arc::new(character));
        self.version += 1;
        self.let_go();
        self.open_tab(PersonTab::Bones);
        // The spine and up is what most are after.
        self.fits = true;
        self.fit();
    }

    fn put_on(&mut self, name: String, file: Vec<u8>) -> Result<(), String> {
        let person = self
            .person()
            .ok_or("only someone with sliders wears that")?;
        let worn = Worn::read(name, file, &person.build)?;
        let at = person.worn.len();
        self.change_person(|person| person.worn.push(worn));
        self.let_go();
        self.open_tab(PersonTab::Clothes);
        self.picked = Some(PersonPart::Worn(at));
        Ok(())
    }

    /// The model of what there is now, which may have to be made first.
    fn finished(&self) -> Result<Arc<Model>, String> {
        let stage = self.stage.as_ref();
        let seen = stage.filter(|stage| stage.version == self.version && self.heat().is_none());
        match seen {
            Some(stage) => Ok(Arc::clone(&stage.model)),
            None => self.made.model().map(Arc::new),
        }
    }
}

/// What something from a file looks like at first, when it gets a colour of its own.
const PLAIN: Finish = Finish::cloth(1.0, 1.0, 1.0);

/// What clothes are made of when they are put on.
fn first_finish(cut: Cut) -> Finish {
    match cut {
        Cut::Tank | Cut::Tee | Cut::Shirt => Finish::cloth(0.92, 0.92, 0.9),
        Cut::Turtleneck => Finish::cloth(0.10, 0.12, 0.20),
        Cut::Hoodie => Finish::cloth(0.86, 0.86, 0.88),
        Cut::Headphones | Cut::Headband => Finish::new(0.90, 0.90, 0.92, 0.0, 0.35),
        Cut::Jacket => Finish::leather(0.12, 0.12, 0.14),
        Cut::Blazer => Finish::cloth(0.13, 0.15, 0.22),
        Cut::Trousers => Finish::cloth(0.17, 0.23, 0.36),
        Cut::Leggings | Cut::Skirt => Finish::cloth(0.09, 0.09, 0.11),
        Cut::Shoes => Finish::cloth(0.88, 0.88, 0.86),
        Cut::Boots | Cut::Gloves | Cut::Belt => Finish::leather(0.12, 0.09, 0.07),
        Cut::Tie => Finish::cloth(0.55, 0.08, 0.10),
        Cut::Glasses => Finish::leather(0.05, 0.05, 0.06),
    }
}

/// Numbers by chance. They don't have to be good ones.
struct Dice(u64);

impl Dice {
    fn new() -> Self {
        use std::hash::{BuildHasher, RandomState};
        Self(RandomState::new().hash_one(0) | 1)
    }

    /// From 0 to 1.
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        let at = (self.roll() * from.len() as f32) as usize;
        from[at.min(from.len() - 1)]
    }
}

impl Editor {
    /// Start someone new.
    pub(crate) fn make_person(&mut self) {
        let clothes = [Cut::Tee, Cut::Trousers, Cut::Shoes];
        let person = Person {
            clothes: clothes
                .map(|cut| Garment::new(cut, first_finish(cut)))
                .into(),
            style: Style::Real,
            ..Person::default()
        };
        self.open_person(Someone::new("Person", Made::Person(person.into()), None));
    }

    /// Change the selected character.
    pub(crate) fn change_person(&mut self) {
        let Some(id) = self.object().map(rndr_motion::Object::id) else {
            return;
        };
        let document = self.document();
        let Some(model) = document.model(id) else {
            return;
        };
        let bones = document.bones(id);
        let root = bones.first().copied().unwrap_or(id);
        let name = document.object(root).map_or("", |o| &o.name).to_owned();
        let made = match Person::from_glb(model.file()) {
            Some(person) => Ok(Made::Person(person.into())),
            None => Character::read(model.file().to_vec()).map(|own| Made::Hand(own.into())),
        };
        match made {
            Ok(made) => self.open_person(Someone::new(&name, made, Some(root))),
            Err(error) => self.status = format!("Can't change {name}: {error}"),
        }
    }

    fn open_person(&mut self, mut someone: Someone) {
        self.pause();
        self.voice.stop();
        someone.follow(&self.wake, self.waits);
        self.someone = Some(Box::new(someone));
    }

    /// Whether there is something new to see of who is being made.
    pub(crate) fn has_person_news(&self) -> bool {
        self.someone.as_ref().is_some_and(|who| who.has_news())
    }

    /// Show what was made of them, and go on with what they do.
    pub(crate) fn follow_person(&mut self, seconds: f32) {
        let Some(who) = &mut self.someone else {
            return;
        };
        who.follow(&self.wake, self.waits);
        who.advance(seconds);
        self.show();
    }

    /// Do something while someone is made.
    pub(crate) fn person_act(&mut self, act: Act) {
        let Some(who) = &mut self.someone else {
            return;
        };
        let is_over =
            matches!(&act, Act::Person(PersonAct::View(e)) if e.kind == PointerKind::Hover);
        let asked = if is_over {
            who.leaving
        } else {
            self.status.clear();
            if who.failed.is_none() {
                who.trouble = None;
            }
            std::mem::take(&mut who.leaving)
        };
        match act {
            Act::Undo => who.step(true),
            Act::Redo => who.step(false),
            Act::Cancel if asked => {}
            Act::Cancel => {
                who.attaching = false;
                who.give_up();
            }
            Act::LetGo => who.let_go(),
            Act::Delete => match who.tab {
                PersonTab::Clothes => who.take_off(),
                PersonTab::Bones => who.remove_bone(),
                _ => {}
            },
            Act::Play => {
                let first = || {
                    let mut moves = who.moves().into_iter();
                    moves
                        .find(|name| name == "Walk")
                        .or_else(|| who.moves().into_iter().next())
                };
                who.does = match who.does {
                    Some(_) => None,
                    None => first(),
                };
                who.pose();
            }
            Act::Save => {
                if self.finish_person() {
                    self.save();
                }
            }
            Act::Person(act) => self.person_does(act, asked),
            _ => {}
        }
        if let Some(who) = &mut self.someone {
            who.follow(&self.wake, self.waits);
        }
        self.show();
    }

    fn person_does(&mut self, act: PersonAct, asked: bool) {
        let Some(who) = &mut self.someone else {
            return;
        };
        match act {
            PersonAct::Tab(tab) => {
                who.let_go();
                who.open_tab(tab);
            }
            PersonAct::Group(group) => {
                who.group = group;
                who.picked = None;
                who.pick_something();
            }
            PersonAct::Style(style) => {
                who.change_person(|person| person.style = style);
                if style == Style::Simple && who.group == screen::MAKE_UP {
                    who.group = "Head";
                    who.picked = None;
                    who.pick_something();
                }
                who.let_go();
            }
            PersonAct::More => who.more = !who.more,
            PersonAct::Pictures => who.pictures = !who.pictures,
            PersonAct::Slide(which, to) => who.slide(which, to),
            PersonAct::Color(part, color) => who.set_finish(part, |finish| finish.color = color),
            PersonAct::Metal(part, to) => who.set_finish(part, |finish| finish.metallic = to),
            PersonAct::Rough(part, to) => who.set_finish(part, |finish| finish.roughness = to),
            PersonAct::SeeThrough(at, to) => who.set_material(at, |m| m.color.a = 1.0 - to),
            PersonAct::Glow(at, color) => who.set_material(at, |m| m.glow = color),
            PersonAct::TwoSided(at, is) => {
                who.set_material(at, |m| m.two_sided = is);
                who.let_go();
            }
            PersonAct::Chance => who.chance(),
            PersonAct::Hair(hair) => {
                who.change_person(|person| person.hair = hair);
                who.let_go();
            }
            PersonAct::Beard(beard) => {
                who.change_person(|person| person.beard = beard);
                who.let_go();
            }
            PersonAct::Wear(cut) => who.wear(cut),
            PersonAct::WearFile => self.choose(Wanted::Clothes),
            PersonAct::Pick(part) => who.picked = who.finish(part).map(|_| part),
            PersonAct::TakeOff => who.take_off(),
            PersonAct::HidesSkin(hides) => {
                if let Some(PersonPart::Worn(at)) = who.picked {
                    who.change_person(|person| person.worn[at].hides_skin = hides);
                    who.let_go();
                }
            }
            PersonAct::AsItWas => {
                if let Some(PersonPart::Worn(at)) = who.picked {
                    who.change_person(|person| person.worn[at].finish = None);
                    who.let_go();
                }
            }
            PersonAct::Picture(part, which) => self.choose(Wanted::Picture(part, which)),
            PersonAct::NoPicture(part, which) => who.set_picture(part, which, None),
            PersonAct::ByHand => who.by_hand(),
            PersonAct::Bone(id) => who.pick_bone(id),
            PersonAct::BoneName(name) => {
                let name: String = name.trim().chars().take(80).collect();
                let id = who.bone;
                let taken = who.character().and_then(|own| own.rig.find(&name));
                if name.is_empty() || taken.is_some() && taken != id {
                    who.trouble = Some("Another bone is called that".into());
                } else if let Some(id) = id {
                    who.change_character(|own| {
                        if let Some(bone) = own.rig.bone_mut(id) {
                            bone.name = name;
                        }
                    });
                    who.let_go();
                }
            }
            PersonAct::BoneTo(axis, to) => {
                if let Some((_, bone)) = who.picked_bone() {
                    let mut at = bone.at;
                    at[axis.min(2)] = to;
                    who.move_bone(at);
                    who.let_go();
                }
            }
            PersonAct::AttachBone => who.attaching = !who.attaching,
            PersonAct::AddBone => who.add_bone(),
            PersonAct::RemoveBone => who.remove_bone(),
            PersonAct::Bind => {
                who.change_character(|own| own.rig.bind(&mut own.mesh));
                who.let_go();
            }
            PersonAct::Brush(paint) => who.brush.paint = paint,
            PersonAct::View(event) => who.point(event),
            PersonAct::Move(does) => {
                who.does = does;
                who.pose();
            }
            PersonAct::Name(name) => {
                who.name = name.chars().take(80).collect();
                who.renamed = true;
            }
            PersonAct::SaveFile => self.choose(Wanted::PersonFile),
            PersonAct::Leave if who.is_changed() && !asked => who.leaving = true,
            PersonAct::Stay => {}
            PersonAct::Leave => {
                self.someone = None;
                self.returned = true;
            }
            PersonAct::Done => {
                self.finish_person();
            }
        }
    }

    /// Go back with them. `false` when nothing can be made of them.
    fn finish_person(&mut self) -> bool {
        let Some(mut who) = self.someone.take() else {
            return false;
        };
        who.let_go();
        let name = who.name.trim().to_owned();
        let done = who.finished().and_then(|model| {
            let Some(id) = who.of else {
                let name = if name.is_empty() { "Person" } else { &name };
                let name = self.free_name(name, &Default::default());
                let at = self.place_for(model.size());
                let id = self.document().next_id();
                let mut clips = model.clips().iter();
                // They stand there and breathe, and aren't frozen.
                let idles = clips.position(|clip| clip.name() == "Idle");
                let mut edits = vec![Edit::AddModel { model, name, at }];
                edits.extend(idles.map(|clip| Edit::Perform {
                    id,
                    clip,
                    frame: 0,
                    repeat: true,
                }));
                let added = self.project.edit(Edit::All(edits));
                added.map_err(|e| e.to_string())?;
                self.select(Some(crate::editor::Pick::Object(id)));
                return Ok(());
            };
            let mut edits = Vec::new();
            if !who.undo.is_empty() {
                edits.push(Edit::SwapModel { id, model });
            }
            let is_new = |o: &rndr_motion::Object| !name.is_empty() && o.name != name;
            if self.document().object(id).is_some_and(is_new) {
                edits.push(Edit::Rename(id, name));
            }
            match edits.is_empty() {
                true => Ok(()),
                false => self
                    .project
                    .edit(Edit::All(edits))
                    .map_err(|e| e.to_string()),
            }
        });
        if let Err(error) = done {
            // What was made stays there to be changed.
            who.trouble = Some(error);
            self.someone = Some(who);
            return false;
        }
        self.returned = true;
        true
    }

    /// The file at `path` is to be put on.
    pub(crate) fn wear_file(&mut self, path: &Path) {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let name: String = name.chars().take(80).collect();
        let read = Character::open(path).and_then(|own| own.to_glb());
        self.with_person(|who| {
            let done = read.and_then(|file| who.put_on(name.clone(), file));
            done.map_err(|error| format!("Can't wear {name}: {error}"))
        });
    }

    /// The file at `path` is a picture for a part.
    pub(crate) fn use_picture(&mut self, path: &Path, part: PersonPart, which: PersonPicture) {
        let read = std::fs::read(path).map_err(|e| e.to_string());
        let read = read.and_then(Picture::new);
        self.with_person(|who| {
            let picture = read.map_err(|error| format!("Can't use that picture: {error}"))?;
            who.set_picture(part, which, Some(picture));
            Ok(())
        });
    }

    pub(crate) fn person_dialog(&self) -> FileDialog {
        let name = self.someone.as_ref().map_or("", |who| who.name.trim());
        let name = if name.is_empty() { "Person" } else { name };
        FileDialog::save()
            .title("Save the character")
            .file_name(format!("{name}.glb"))
    }

    /// Write a file of them.
    pub(crate) fn save_person(&mut self, path: &Path) {
        let path = match path.extension() {
            Some(_) => path.to_owned(),
            None => path.with_extension("glb"),
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let mut status = format!("Saved {name}");
        self.with_person(|who| {
            let written = who.finished().and_then(|model| {
                let written = std::fs::write(&path, model.file());
                written.map_err(|e| e.to_string())
            });
            written.map_err(|error| format!("Can't save {name}: {error}"))?;
            Ok(())
        });
        if self
            .someone
            .as_ref()
            .is_some_and(|who| who.trouble.is_some())
        {
            status.clear();
        }
        self.status = status;
    }

    /// Files that are dropped are clothes, or a picture for what is picked.
    pub(crate) fn dropped_on_person(&mut self, path: &Path) {
        let end = path.extension().unwrap_or_default().to_string_lossy();
        let picked = self.someone.as_ref().and_then(|who| who.picked);
        match (end.to_lowercase().as_str(), picked) {
            ("png" | "jpg" | "jpeg", Some(part)) => {
                self.use_picture(path, part, PersonPicture::Color);
            }
            _ => self.wear_file(path),
        }
    }

    fn with_person(&mut self, does: impl FnOnce(&mut Someone) -> Result<(), String>) {
        let Some(who) = &mut self.someone else {
            return;
        };
        self.status.clear();
        who.trouble = does(who).err();
        who.follow(&self.wake, self.waits);
        self.show();
    }
}

impl Someone {
    fn set_material(&mut self, at: usize, change: impl FnOnce(&mut rndr_character::Material)) {
        self.change_character(|own| own.materials.get_mut(at).map(change));
    }

    /// What there is to say, if anything.
    fn note(&self) -> String {
        if let Some(trouble) = &self.trouble {
            return trouble.clone();
        }
        match self.tab {
            _ if self.attaching => "Pick the bone it hangs from".into(),
            _ if self.stage.is_none() => "One moment…".into(),
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests;
