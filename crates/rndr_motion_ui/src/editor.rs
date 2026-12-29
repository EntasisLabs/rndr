//! What the editor is doing, and what each action changes.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rndr_core::{Color, FileDialog, NopWake, Wake};
use rndr_kit::{PointerButton, PointerEvent, PointerKind};
use rndr_motion::glam::Vec3;
use rndr_motion::{
    Block, BlockId, CameraPart, Cue, Document, Ease, Edit, EditError, Face, Fog, Gizmo, Grab, Ink,
    Light, Model, Moment, Motions, Object, ObjectId, OrbitCamera, Placed, PostProcess, Printer,
    Project, Property, Role, Rub, Scene3d, Shape, SharedScene, Shift, SkyKind, Sound, SoundTrack,
    Terrain, Tool, Track, TrackEdit, View, ViewMode,
};

use crate::export::{Export, Exported, Shot};
use crate::face;
use crate::file;
use crate::game::{Game, NOBODY, ORBIT};
use crate::hud_maker::{is_hud, HudAct, HudMaker, Where};
use crate::level::{Level, Pull};
use crate::looks::{LookNumber, SkyColor};
use crate::maker::{MakeAct, Maker};
use crate::materials::{LightingRig, MaterialPreset};
use crate::modeling::{ModelDrag, Modeling, StepAct, StepNumber};
use crate::moves::{film_edit, whole_edit, Motion};
use crate::pack::{Package, System};
use crate::people::{PersonAct, PersonPart, PersonPicture, Someone};
use crate::pieces::read_color;
use crate::playback::Voice;
use crate::printing::{is_for_still, Print, PrintFile};
use crate::shelf::{Section, Shelf, Thing};
use crate::starts::Start;
use crate::sun;
use crate::timeline::{Hold, Span, Timeline};

/// What the names of scenes end with.
const SCENE: &str = ".motion.json";
/// Colours new objects take in turn.
const COLORS: [&str; 6] = [
    "#7a86c8", "#e0785a", "#4fb39a", "#d9a441", "#b06fc4", "#6aa5d8",
];
/// Colours beside the pen. It starts with the first.
pub(crate) const PENS: [&str; 14] = [
    "#16161f", "#5c6070", "#a9adba", "#ffffff", "#7a4a2b", "#c98a5a", "#f2d3b0", //
    "#e0483e", "#f0883a", "#f6cf45", "#4cae5b", "#3f9fd8", "#5560d0", "#c25bb0",
];
const PEN_WIDTHS: std::ops::RangeInclusive<f32> = 1.0..=200.0;
/// How far from the pointer the eraser reaches, in drawing units.
const ERASER: f32 = 8.0;
/// Points between two places the eraser looks at in a quick drag.
const ERASER_STEP: f32 = 3.0;
const NOT_A_COLOR: &str = "Write a colour like #7a86c8";
/// How much of an arrow is its tip.
const TIP: f32 = 20.0;
/// A press that moves less than this is a click.
pub(crate) const CLICK: f32 = 3.0;

/// What dragging in the viewport does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Pull an object's handles.
    Handles(Tool),
    /// Pull on the parts of a figure.
    Pose,
    /// Draw on the faces of objects.
    Draw,
    /// Erase strokes.
    Erase,
    /// Pull the sides of something solid out, or push them in.
    Push,
    /// Take the sharpness off edges.
    Bevel,
    /// Draw on the sides of something solid, to cut that out or have it stand out.
    Sketch,
}

impl Mode {
    /// Whether `tool` in the toolbar stands for this. The eraser is with the
    /// pen.
    pub(crate) fn is_under(self, tool: Self) -> bool {
        self == tool || (self, tool) == (Self::Erase, Self::Draw)
    }

    /// Whether it changes the shape of what is there.
    pub(crate) fn models(self) -> bool {
        matches!(self, Self::Push | Self::Bevel | Self::Sketch)
    }
}

/// What the inspector shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// An object.
    Object(ObjectId),
    /// The light.
    Light,
    /// The video's length and size.
    Video,
    /// What films the video.
    Camera,
    /// What a game sounds like.
    Sounds,
}

/// Something with keys. It has a row in the timeline, and three numbers in
/// the inspector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// Of the selected object.
    Object(Property),
    /// Of the camera.
    Camera(CameraPart),
    /// One of [`Document::morphs`] of the selected character. It has one number.
    Morph(usize),
    /// All of an object, with what is attached to it.
    Whole(ObjectId),
    /// All of the camera.
    Film,
}

/// What the editor is set up for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Work {
    /// Putting things somewhere, for good.
    #[default]
    Build,
    /// Saying where they are at each moment.
    Animate,
}

/// A part of the screen that is only there when it is wanted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra {
    /// What is seldom changed about an object.
    More,
    /// A row in the timeline for each property of what is selected.
    Details,
    /// What the keys do.
    Keys,
}

/// What a file is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wanted {
    /// A model to add.
    Model,
    /// Animations for this character.
    Animations(ObjectId),
    /// A sound for the timeline.
    Sound,
    /// A sound for a moment in a game.
    SoundOf(Moment),
    /// A place for a game.
    Game,
    /// A scene to go on with.
    Scene,
    /// A place for this scene.
    Place,
    /// A place for the file of a printer, which is of this kind when its name doesn't say.
    Print(PrintFile),
    /// Something to put on whoever is made.
    Clothes,
    /// A picture for a part of whoever is made.
    Picture(PersonPart, PersonPicture),
    /// A place for a file of whoever is made.
    PersonFile,
    /// A HUD to go on with.
    Hud,
    /// A place for a HUD.
    HudPlace,
    /// A picture for a HUD.
    HudPicture,
}

/// What comes in place of this scene, once it is saved or given up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// The choice of what to start from.
    New,
    /// A file that is still to be chosen.
    Open,
    /// This file.
    File(PathBuf),
}

/// What to do with changes that aren't saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    /// Write them to the file first.
    Save,
    /// Give them up.
    Discard,
    /// Stay here.
    Stay,
}

/// A number of the light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightNumber {
    /// Degrees around, from +Z toward +X.
    Around,
    /// Degrees up from the horizon.
    Up,
    /// [`Light::intensity`].
    Strength,
    /// [`Light::ambient`].
    Fill,
    /// [`Light::softness`].
    Softness,
}

/// A number of the video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoNumber {
    /// Seconds from the first frame to the last.
    Length,
    /// Frames each second.
    FrameRate,
    /// Pixels across.
    Width,
    /// Pixels down.
    Height,
}

/// A text field in the inspector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// The object's name.
    Name,
    /// How high the selected character is.
    Tall,
    /// The colour of the object or the light, such as `#7a86c8`.
    Color,
    /// One axis: 0 for X, 1 for Y, 2 for Z.
    Number(Channel, usize),
    /// One axis of the object's joint.
    Joint(usize),
    /// The pen's colour.
    PenColor,
    /// The pen's width, in drawing units.
    PenWidth,
    /// A number of the light.
    Light(LightNumber),
    /// A number of the video.
    Video(VideoNumber),
    /// How loud a file is that a game plays at a moment, in percent.
    SoundOf(Moment),
    /// How loud the sound is, in percent.
    Volume,
    /// How strong one of [`Document::morphs`] of the selected character is.
    Morph(usize),
    /// How much of something the selected object or the sky has, in percent.
    Look(LookNumber),
    /// A colour of the sky.
    Sky(SkyColor),
    /// What the selected objects are called in the library.
    Keep,
    /// How wide, deep and high the printer is, in millimetres.
    Bed(usize),
    /// A number of the step that shows of what is modeled.
    Step(StepNumber),
}

/// Everything a person can do.
#[derive(Clone, Debug)]
pub enum Act {
    /// Begin something new.
    New,
    /// Ask for a file to open.
    Open,
    /// Say what is to become of changes, before something else is opened.
    Leave(Leave),
    /// Start from one of the scenes there are for that.
    Begin(Start),
    /// The pointer on the picture of one.
    StartPicture(Start, PointerEvent),
    /// Set the editor up for building or for animating.
    Work(Work),
    /// Show a part of the screen, or hide it.
    Show(Extra),
    /// Show another part of the library.
    Browse(Section),
    /// Add something from the library.
    Add(Thing),
    /// The pointer on a picture in the library.
    Carry(Thing, PointerEvent),
    /// Make a shape that isn't there yet.
    MakeShape,
    /// Do something while a shape is made.
    Shape(MakeAct),
    /// Make the HUD that shows over this scene in a game.
    Hud,
    /// Do something while a HUD is made.
    Huds(HudAct),
    /// Make someone who isn't there yet.
    MakePerson,
    /// Change the selected character: their build, clothes, bones and materials.
    ChangePerson,
    /// Do something while someone is made.
    Person(PersonAct),
    /// Change the shape of the selected object, which was made.
    ChangeShape,
    /// Change the shape of something in My shapes, by where it is there.
    ChangeKept(usize),
    /// Put what is selected into the library, as one thing.
    Keep,
    /// Put all of it into the library, as one thing, unless only some is selected.
    KeepAll,
    /// Take something in My shapes out of the library.
    Forget(usize),
    /// Show the parts of an object in the list, or hide them.
    Unfold(ObjectId),
    /// Select an object too, or not any more.
    AlsoSelect(ObjectId),
    /// Select every object.
    SelectAll,
    /// Put a copy of what is selected beside it, or as far away as the last copy
    /// was moved.
    Duplicate,
    /// Keep a copy of what is selected.
    Copy,
    /// Add what was copied, in the middle of the view.
    Paste,
    /// Put what is selected down on what is under it.
    Drop,
    /// Have things move, turn and grow in steps, or stop that.
    Snap,
    /// Change how large the steps are.
    NextStep,
    /// Make what is selected a hole in what is printed, or solid.
    Hole(bool),
    /// Show the holes that were cut, or only what is left.
    ShowHoles,
    /// Have a printer that is this wide, deep and high.
    Printer(Printer),
    /// Do what puts an end to a trouble with what is printed, by where it is in the list.
    Fix(usize),
    /// Select what a trouble is about.
    ShowTrouble(usize),
    /// Show what there is to say about the print.
    ShowPrint,
    /// Ask where to put a file for the printer.
    Print(PrintFile),
    /// Ask for a model to add.
    Import,
    /// Ask for a file with animations for the selected character.
    Borrow,
    /// Attach the selected object to the next one that is picked.
    Attach,
    /// Attach the selected object to nothing.
    Detach,
    /// Plant the selected object, or let go of it.
    Plant(bool),
    /// Make keys of an animation the selected character came with, from this
    /// frame on. Once, or again and again until the end.
    Perform {
        /// Which of [`Document::clips`].
        clip: usize,
        /// Whether to fill the rest of the video.
        repeat: bool,
    },
    /// Change the point the selected object turns about.
    Joint(Vec3),
    /// Delete the selected key, animation or sound, or else the selected objects
    /// or camera.
    Delete,
    /// Do something with the steps that made the selected object.
    Model(StepAct),
    /// Take the selected animation off the timeline.
    RemoveBlock,
    /// Stop the drag in progress and put things back.
    Cancel,
    /// Go back a step.
    Undo,
    /// Go forward a step.
    Redo,
    /// Write the file.
    Save,
    /// Write a video of the animation, or stop writing it. The document's
    /// camera films it, or without one, the current view.
    Export,
    /// Change what dragging does.
    Mode(Mode),
    /// Select something in the scene.
    Select(Pick),
    /// Text typed so far in a field.
    Type(Field, String),
    /// Enter in a field.
    Submit(Field, String),
    /// Add a key on this frame, or remove the one there.
    ToggleKey(Channel),
    /// Change what the selected object is in a game.
    Role(Role),
    /// Put the camera where the current view is, making it if there is none.
    PlaceCamera,
    /// Take the camera out.
    RemoveCamera,
    /// Show what the camera films, or go back to the editor's own view.
    LookThrough,
    /// Add a key on this frame for everything that can have one.
    KeyAll,
    /// Change how the selected key leaves for the next.
    Ease(Ease),
    /// Have the selected objects do something again and again.
    Motion(Motion),
    /// Take everything away that the selected objects do over time.
    StandStill,
    /// Give the light its first settings back.
    ResetLight,
    /// The pointer on the pad that aims the light.
    Aim(PointerEvent),
    /// Change the video's width and height.
    Size([u32; 2]),
    /// The pointer on the pen's colours.
    Swatch(PointerEvent),
    /// The pointer on the colours for the selected objects.
    Paint(PointerEvent),
    /// Make the pen this many times as wide.
    Widen(f32),
    /// Clear the drawings off the selected object.
    EraseDrawings,
    /// Play, or stop.
    Play,
    /// Walk around in the scene, or stop that.
    PlayMode,
    /// Play again from the start, once the game is won or lost.
    PlayAgain,
    /// Ask where to put a game that can be played without the editor.
    ExportGame,
    /// Hide what the last game that was exported needs.
    Heard,
    /// Go to the first frame.
    Start,
    /// Look at the selected object.
    Look,
    /// Move this many frames.
    Step(i32),
    /// The pointer in the viewport.
    Viewport(PointerEvent),
    /// Show this many times as many frames in the timeline, around the
    /// playhead.
    Zoom(f32),
    /// Show the whole animation in the timeline.
    ShowAll,
    /// The pointer in the timeline.
    Timeline(PointerEvent),
    /// Ask for a sound to add.
    AddSound,
    /// Take the sound out.
    RemoveSound,
    /// Hear what a game sounds like at a moment.
    HearSoundOf(Moment),
    /// Ask for a file for that.
    ChooseSoundOf(Moment),
    /// Go back to the usual one.
    UsualSoundOf(Moment),
    /// Show the keys of a shape of the face in the timeline, or stop that.
    PickMorph(usize),
    /// Only list the shapes of a face with this in their names.
    FindMorph(String),
    /// Make a shape of the face this strong, in a drag that [`Act::LetGo`] ends.
    SlideMorph(usize, f32),
    /// Put a sky behind the scene, or take it away.
    Sky(Option<SkyKind>),
    /// Make something about the looks this much, from 0 to 1, in a drag that
    /// [`Act::LetGo`] ends.
    SlideLook(LookNumber, f32),
    /// Have the selected object look as it does by itself.
    ResetLook,
    /// Switch how the viewport shades the scene.
    ViewMode(ViewMode),
    /// Cycle to the next viewport shading mode.
    NextViewMode,
    /// Toggle screen-space reflections in the viewport.
    ToggleSsr,
    /// Toggle exponential height fog & volumetric shafts in the viewport.
    ToggleFog,
    /// Toggle procedural terrain & instanced foliage in the viewport.
    ToggleTerrain,
    /// Cycle cinematic post-processing preset (Off, Cinema, DoF, Vintage).
    CyclePost,
    /// Cycle procedural PBR material preset on the selected object(s).
    CycleMaterial,
    /// Cycle curated local multi-light studio rig (Sun, 3-Point, Neon, Torch).
    CycleLights,
    /// A slider was let go.
    LetGo,
}

pub(crate) enum Drag {
    /// Turning the camera, or sliding it. `from` is where the press was, until it moves.
    Orbit {
        last: [f32; 2],
        from: Option<[f32; 2]>,
        slide: bool,
    },
    Handle {
        id: ObjectId,
        property: Property,
        grab: Grab,
    },
    /// Pulling something out of the library. There were `count` objects before.
    Carry {
        thing: Thing,
        count: usize,
        from: [f32; 2],
        pulled: bool,
    },
    /// Sliding things over the ground by hand. `press` is where the pointer went down,
    /// until it moves, and `from` that place in the scene.
    Hand {
        id: ObjectId,
        press: Option<[f32; 2]>,
        from: Vec3,
    },
    /// Pulling on everything that is selected, or on a copy.
    Several(Pull),
    /// Pulling on something to model it.
    Model(Box<ModelDrag>),
    /// Drawing a box around things to select them, from one corner to another.
    Band {
        from: [f32; 2],
        to: Option<[f32; 2]>,
    },
    /// Pulling on a part. `press` is where, until it moves, and `from` is that
    /// place on the part.
    Pose {
        id: ObjectId,
        press: Option<[f32; 2]>,
        from: Vec3,
    },
    Ink {
        id: ObjectId,
        face: Face,
        ink: Ink,
    },
    /// `last` is where the pointer was.
    Rub {
        last: [f32; 2],
        rubs: Vec<Rub>,
    },
    Scrub,
    /// Sliding the timeline. The pointer was last here.
    Slide(f32),
    Aim,
    Key {
        channel: Channel,
        from: u32,
    },
    /// `block` is how it was, and the pointer went down at `from`.
    Block {
        block: Block,
        hold: Hold,
        from: f32,
    },
    /// The same for the sound.
    Sound {
        cue: Cue,
        hold: Hold,
        from: f32,
    },
    /// The slider of a shape of the face.
    Morph(usize),
    /// The slider of something about the looks.
    Look(LookNumber),
    /// Escape put things back, and the slider is still held.
    GivenUp,
}

/// The editor's screen.
pub struct Editor {
    pub(crate) project: Project,
    saved: Document,
    pub(crate) path: Option<PathBuf>,
    pub(crate) selected: Option<Pick>,
    pub(crate) level: Level,
    pub(crate) shelf: Shelf,
    pub(crate) work: Work,
    /// Whether [`Extra::More`], [`Extra::Details`] and [`Extra::Keys`] show.
    pub(crate) shows_more: bool,
    pub(crate) shows_details: bool,
    pub(crate) shows_keys: bool,
    /// Objects whose parts are in the list.
    pub(crate) unfolded: HashSet<ObjectId>,
    /// The first row that the timeline shows.
    pub(crate) lane: usize,
    /// The scenes to start from are on screen.
    pub(crate) starting: bool,
    /// What waits for an answer about unsaved changes.
    pub(crate) next: Option<Next>,
    pub(crate) key: Option<(Channel, u32)>,
    /// The animation on the timeline that is selected, which a key isn't then.
    pub(crate) block: Option<BlockId>,
    /// The sound is selected, which a key or an animation isn't then.
    pub(crate) on_sound: bool,
    /// The next object picked is what the selected one is attached to.
    pub(crate) attaching: bool,
    pub(crate) mode: Mode,
    pub(crate) pen: Color,
    pen_width: f32,
    /// Between frames only while playing.
    pub(crate) frame: f32,
    /// The frame rate `frame` counts in.
    fps: u32,
    pub(crate) playing: bool,
    /// The part of the timeline that shows, when it isn't all of it.
    zoom: Option<Span>,
    /// The editor's own view.
    pub(crate) camera: OrbitCamera,
    /// Whether the document's camera is shown in place of it.
    pub(crate) through: bool,
    /// The handle under the pointer.
    pub(crate) hover: Option<usize>,
    pub(crate) drag: Option<Drag>,
    /// Text in a field that hasn't been accepted.
    pub(crate) draft: Option<(Field, String)>,
    pub(crate) status: String,
    /// A window to choose a file in is wanted.
    pub(crate) choosing: bool,
    /// What it is for.
    pub(crate) wanted: Option<Wanted>,
    /// A sound of a game is heard, until something else is done.
    hearing: bool,
    /// What to know about the game that was exported, until it is read.
    pub(crate) told: Option<String>,
    pub(crate) voice: Voice,
    pub(crate) export: Option<Export>,
    /// The export's progress as last shown.
    percent: u32,
    pub(crate) face: face::Face,
    pub(crate) game: Option<Game>,
    /// The shape that is being made, which is all there is to do then.
    pub(crate) maker: Option<Maker>,
    /// The HUD that is being made.
    pub(crate) huds: Option<Box<HudMaker>>,
    /// What a picture is chosen for in it.
    pub(crate) hud_picture: Option<Where>,
    /// Who is being made, which is all there is to do then.
    pub(crate) someone: Option<Box<Someone>>,
    pub(crate) print: Print,
    pub(crate) model: Modeling,
    /// How the viewport shades the scene (Lit, Clay, Normals, Material, AO, Cascades, Wireframe, Unlit).
    pub(crate) view_mode: ViewMode,
    /// Play mode has just stopped, so its panels are to be back at once.
    pub(crate) returned: bool,
    /// There is no window that others look at meanwhile, so what takes a while is waited for.
    pub(crate) waits: bool,
    /// Asks for a frame when there is progress to show.
    pub(crate) wake: Arc<dyn Wake>,
    shown: SharedScene,
}

impl Default for Editor {
    fn default() -> Self {
        let mut project = Project::default();
        let first = Object::cube("Cube", read_color(COLORS[0]).unwrap_or(Color::WHITE));
        // The first cube is where work starts, not a step to undo.
        let selected = project.add(first).ok().map(Pick::Object);
        Self::with(Project::new(project.document().clone()), selected, None)
    }
}

impl Editor {
    fn post_preset_index(&self) -> u8 {
        let post = self.document().post();
        if post.is_neutral() {
            0
        } else if post.dof_aperture > 1e-4 {
            2
        } else if post == PostProcess::vintage() {
            3
        } else {
            1
        }
    }

    /// Display name for the active cinematic post-processing preset button.
    pub(crate) fn post_preset_name(&self) -> &'static str {
        match self.post_preset_index() {
            1 => "Cinema",
            2 => "DoF",
            3 => "Vintage",
            _ => "Grade",
        }
    }

    /// Display name for the active studio lighting rig button, derived from [`Document::lights`].
    pub(crate) fn lighting_rig_name(&self) -> &'static str {
        match LightingRig::match_lights(self.document().lights()) {
            Some(rig) => rig.name(),
            None => "Lights",
        }
    }

    /// Non-bone object ids in the current selection that can receive procedural
    /// material presets. A folded whole expands to all of its non-bone parts.
    fn paintable_selection(&self) -> Vec<ObjectId> {
        let document = self.document();
        let mut seen = HashSet::new();
        let mut targets = Vec::new();
        for id in self.selection() {
            let Some(object) = document.object(id) else {
                continue;
            };
            if object.parent().is_none() && !self.unfolded.contains(&id) {
                for part in crate::moves::parts(document, id) {
                    if part.shape != Shape::Bone && seen.insert(part.id()) {
                        targets.push(part.id());
                    }
                }
            } else if object.shape != Shape::Bone && seen.insert(id) {
                targets.push(id);
            }
        }
        targets
    }

    /// Whether the current selection contains at least one non-bone object that
    /// can receive a procedural material preset.
    pub(crate) fn can_cycle_material(&self) -> bool {
        !self.paintable_selection().is_empty()
    }

    /// Active procedural PBR material preset for the primary paintable selected object.
    pub(crate) fn selected_material_preset(&self) -> MaterialPreset {
        self.paintable_selection()
            .first()
            .and_then(|id| self.document().object(*id))
            .map_or(MaterialPreset::None, |obj| obj.material)
    }

    fn with(project: Project, selected: Option<Pick>, path: Option<PathBuf>) -> Self {
        let mut editor = Self {
            saved: project.document().clone(),
            fps: project.document().fps(),
            project,
            path,
            selected,
            level: Level::default(),
            shelf: Shelf::default(),
            work: Work::default(),
            shows_more: false,
            shows_details: false,
            shows_keys: false,
            unfolded: HashSet::new(),
            lane: 0,
            starting: false,
            next: None,
            key: None,
            block: None,
            on_sound: false,
            attaching: false,
            mode: Mode::Handles(Tool::Move),
            pen: read_color(PENS[0]).unwrap_or(Color::BLACK),
            pen_width: 9.0,
            frame: 0.0,
            playing: false,
            zoom: None,
            camera: OrbitCamera {
                target: Vec3::Y * 0.5,
                distance: 5.0,
                ..OrbitCamera::default()
            },
            through: false,
            hover: None,
            drag: None,
            draft: None,
            status: String::new(),
            choosing: false,
            wanted: None,
            hearing: false,
            told: None,
            voice: Voice::default(),
            export: None,
            percent: 0,
            face: face::Face::default(),
            game: None,
            maker: None,
            huds: None,
            hud_picture: None,
            someone: None,
            print: Print::default(),
            model: Modeling::default(),
            view_mode: ViewMode::Lit,
            returned: false,
            waits: true,
            wake: Arc::new(NopWake),
            shown: SharedScene::default(),
        };
        editor.meet_shapes();
        editor.check_print();
        editor.show();
        editor
    }

    /// Nothing at all.
    pub(crate) fn empty() -> Self {
        Self::with(Project::default(), None, None)
    }

    /// With the scenes to start from on screen.
    pub fn welcome() -> Self {
        Self {
            starting: true,
            ..Self::empty()
        }
    }

    /// What there is now is where work starts: there is nothing to undo or to save.
    pub(crate) fn fresh(&mut self) {
        self.project = Project::new(self.document().clone());
        self.saved = self.document().clone();
        self.check_print();
        self.show();
    }

    /// Something was brought to the choice of scenes, so it is the start of a new one.
    /// What was there before stays as its file has it.
    fn start_with_it(&mut self) {
        if self.starting {
            self.turn_to(Self::empty());
        }
    }

    /// Go on with another scene. What belongs to the window stays.
    pub(crate) fn turn_to(&mut self, mut other: Self) {
        self.voice.stop();
        std::mem::swap(&mut other.voice, &mut self.voice);
        std::mem::swap(&mut other.export, &mut self.export);
        std::mem::swap(&mut other.shown, &mut self.shown);
        other.wake = Arc::clone(&self.wake);
        other.waits = self.waits;
        other.shelf.hand.set(self.shelf.hand.get());
        other.level.held = self.level.held;
        other.level.copied = self.level.copied.take();
        other.shelf.own = std::mem::take(&mut self.shelf.own);
        other.meet_shapes();
        // Its panels are there at once.
        other.returned = true;
        *self = other;
        self.show();
    }

    /// Open the document at `path`. When nothing is there yet, saving makes it.
    pub fn open(path: &Path) -> Result<Self, String> {
        if is_hud(path) {
            let mut editor = Self::welcome();
            editor.open_hud(path)?;
            return Ok(editor);
        }
        let Some(document) = file::read(path)? else {
            return Ok(Self {
                path: Some(path.to_owned()),
                ..Self::default()
            });
        };
        let selected = document.objects().first().map(|o| Pick::Object(o.id()));
        let project = Project::new(document);
        let mut editor = Self::with(project, selected, Some(path.to_owned()));
        editor.set_up_print();
        editor.set_up_model();
        Ok(editor)
    }

    /// The document as it is now.
    pub fn document(&self) -> &Document {
        self.project.document()
    }

    /// The scene on screen, for a [`Viewport`](rndr_motion::Viewport).
    pub fn shown(&self) -> SharedScene {
        SharedScene::clone(&self.shown)
    }

    /// Whether it is playing.
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Whether there are changes that aren't in the file.
    pub fn is_changed(&self) -> bool {
        let makes = self.maker.as_ref().is_some_and(Maker::is_changed);
        let who = self.someone.as_ref().is_some_and(|who| who.is_changed());
        makes || who || self.has_changed_hud() || self.saved != *self.document()
    }

    pub(crate) fn title(&self) -> String {
        let hud = self.huds.as_ref().and_then(|huds| huds.path());
        let name = hud.or(self.path.as_deref()).and_then(|p| p.file_name());
        match name {
            Some(name) => format!("{} · rndr motion", name.to_string_lossy()),
            None => "rndr motion".into(),
        }
    }

    pub(crate) fn object(&self) -> Option<&Object> {
        match self.selected? {
            Pick::Object(id) => self.document().object(id),
            Pick::Light | Pick::Video | Pick::Camera | Pick::Sounds => None,
        }
    }

    /// Where the selected object is now.
    pub(crate) fn placed(&self) -> Option<Placed> {
        self.document().placed(self.object()?.id(), self.frame)
    }

    /// The scene's objects with how deep each is, and whether its parts show, if it has
    /// any. Parts only show when that is asked for, or while one of them is selected, as
    /// there can be a great many.
    pub(crate) fn listed(&self) -> Vec<(&Object, usize, Option<bool>)> {
        let document = self.document();
        let own = self.object().filter(|o| o.parent().is_some());
        let own = own.map(|o| document.whole(o.id()));
        let tree = document.tree();
        let mut all = Vec::new();
        let mut is_open = false;
        for (at, (object, depth)) in tree.iter().enumerate() {
            let has_parts = tree.get(at + 1).is_some_and(|(_, next)| next > depth);
            if *depth == 0 {
                // There is little in something to print, and the holes are what matters.
                is_open = self.prints()
                    || own == Some(object.id())
                    || self.unfolded.contains(&object.id());
                let folds = has_parts && !self.prints();
                all.push((*object, 0, folds.then_some(is_open)));
            } else if is_open {
                all.push((*object, *depth, None));
            }
        }
        all
    }

    /// The name of what the selected object is attached to.
    pub(crate) fn attached_to(&self) -> Option<&str> {
        let parent = self.document().object(self.object()?.parent()?)?;
        Some(&parent.name)
    }

    /// The name of what is planted at the end of the selected object's limb.
    pub(crate) fn held_by(&self) -> Option<&str> {
        let end = self.document().held_by(self.object()?.id())?;
        Some(&end.name)
    }

    /// What the document's camera films now, while looking through it.
    fn filmed(&self) -> Option<OrbitCamera> {
        let camera = self.document().camera().filter(|_| self.through)?;
        Some(camera.at(self.frame))
    }

    /// The view on screen. Looking through the camera, the whole video fits.
    pub(crate) fn seen(&self) -> OrbitCamera {
        let [width, height] = self.document().size();
        self.filmed().map_or(self.camera, |camera| OrbitCamera {
            fit: width as f32 / height as f32,
            ..camera
        })
    }

    /// What has keys in the selection. The timeline always has rows.
    pub(crate) fn channels(&self) -> Vec<Channel> {
        match self.selected {
            Some(Pick::Camera) => CameraPart::ALL.map(Channel::Camera).into(),
            _ => Property::ALL.map(Channel::Object).into(),
        }
    }

    /// The track behind `channel`, if what it belongs to is selected.
    pub(crate) fn track(&self, channel: Channel) -> Option<&Track> {
        match channel {
            Channel::Object(property) => Some(self.object()?.track(property)),
            Channel::Camera(part) => {
                let camera = self.document().camera()?;
                (self.selected == Some(Pick::Camera)).then(|| camera.track(part))
            }
            Channel::Morph(shape) => self.document().morph(self.object()?.id(), shape),
            Channel::Whole(_) | Channel::Film => None,
        }
    }

    /// `edit` of the track behind `channel`, for the document.
    pub(crate) fn track_edit(&self, channel: Channel, edit: TrackEdit) -> Option<Edit> {
        let property = match channel {
            Channel::Camera(part) => return Some(Edit::Camera(part, edit)),
            Channel::Morph(shape) => {
                let id = self.object()?.id();
                return Some(Edit::Morph { id, shape, edit });
            }
            // In a drag, the keys are where they were before it.
            Channel::Whole(id) => return whole_edit(self.project.start(), id, edit),
            Channel::Film => return film_edit(self.project.start(), edit),
            Channel::Object(property) => property,
        };
        let id = self.object()?.id();
        Some(match edit {
            TrackEdit::Set { frame, value } => Edit::Set {
                id,
                property,
                frame,
                value,
            },
            TrackEdit::AddKey(frame) => Edit::AddKey(id, property, frame),
            TrackEdit::RemoveKey(frame) => Edit::RemoveKey(id, property, frame),
            TrackEdit::MoveKey { from, to } => Edit::MoveKey {
                id,
                property,
                from,
                to,
            },
            TrackEdit::SetEase(frame, ease) => Edit::SetEase(id, property, frame, ease),
        })
    }

    /// The whole frame the playhead is on.
    pub(crate) fn on_frame(&self) -> u32 {
        (self.frame.round() as u32).min(self.document().last_frame())
    }

    pub(crate) fn is_typing(&self) -> bool {
        self.draft.is_some()
    }

    pub(crate) fn is_drawing(&self) -> bool {
        matches!(self.drag, Some(Drag::Ink { .. } | Drag::Rub { .. }))
    }

    pub(crate) fn held_axis(&self) -> Option<usize> {
        match &self.drag {
            Some(Drag::Handle { grab, .. }) => Some(grab.axis()),
            Some(Drag::Several(pull)) => Some(pull.grab.axis()),
            _ => None,
        }
    }

    /// What `field` shows: what is being typed, or what the document has.
    pub(crate) fn text(&self, field: Field) -> String {
        if let Some((_, draft)) = self.draft.as_ref().filter(|(f, _)| *f == field) {
            return draft.clone();
        }
        match field {
            Field::PenColor => return write_color(self.pen),
            Field::PenWidth => return number(self.pen_width),
            Field::Keep => return self.keep_name(),
            Field::Look(which) => return number(self.percent(which)),
            Field::SoundOf(moment) => {
                return self.loudness_of(moment).map_or_else(String::new, number)
            }
            Field::Sky(which) => return self.sky_color(which),
            Field::Bed(side) => return self.bed_side(side).map_or_else(String::new, number),
            Field::Step(which) => {
                return self.step_number(which).map_or_else(String::new, number);
            }
            _ => {}
        }
        let document = self.document();
        if field == Field::Volume {
            let volume = document.sound().map(|s| s.cue().volume * 100.0);
            return volume.map_or_else(String::new, number);
        }
        if let Field::Video(which) = field {
            let [width, height] = document.size();
            return number(match which {
                VideoNumber::Length => document.last_frame() as f32 / document.fps() as f32,
                VideoNumber::FrameRate => document.fps() as f32,
                VideoNumber::Width => width as f32,
                VideoNumber::Height => height as f32,
            });
        }
        let light = document.light();
        if let Field::Light(which) = field {
            let [around, up] = light.angles();
            return number(match which {
                LightNumber::Around => around,
                LightNumber::Up => up,
                LightNumber::Strength => light.intensity,
                LightNumber::Fill => light.ambient,
                LightNumber::Softness => light.softness,
            });
        }
        if field == Field::Color && matches!(self.selected, None | Some(Pick::Light)) {
            return write_color(light.color);
        }
        if let Field::Number(channel, axis) = field {
            let track = self.track(channel);
            let times = self.times(channel, axis);
            return track.map_or_else(String::new, |t| number(t.at(self.frame)[axis] * times));
        }
        if let Field::Morph(shape) = field {
            return self.text(Field::Number(Channel::Morph(shape), 0));
        }
        let Some(object) = self.object() else {
            return String::new();
        };
        match field {
            Field::Name => object.name.clone(),
            Field::Tall => self
                .tall()
                .map_or_else(String::new, |[low, high]| number(high.y - low.y)),
            Field::Color => write_color(self.color_of(object.id()).unwrap_or(object.color)),
            Field::Joint(axis) => number(object.joint[axis]),
            _ => String::new(),
        }
    }

    /// Move the playhead on by `passed`, when playing. When a sound is heard, that
    /// says where it is instead.
    pub fn advance(&mut self, passed: Duration) {
        if self.playing {
            if let Some(trouble) = self.voice.trouble() {
                self.status = format!("Can't play the sound: {trouble}");
            }
            let last = self.document().last_frame() as f32;
            let fps = self.document().fps();
            let on = match self.voice.at() {
                Some(seconds) => (seconds * f64::from(fps)) as f32,
                None => self.frame + passed.as_secs_f32() * fps as f32,
            };
            self.frame = on % last;
            // A page at a time, so that it isn't always moving.
            if self.frame > self.span().to() {
                self.look_at(Span {
                    from: self.frame,
                    ..self.span()
                });
            }
            self.follow();
            self.show();
        }
    }

    /// The part of the animation that the timeline shows.
    pub(crate) fn span(&self) -> Span {
        let last = self.document().last_frame();
        self.zoom.unwrap_or(Span::all(last))
    }

    fn look_at(&mut self, span: Span) {
        let last = self.document().last_frame();
        let span = span.inside(last);
        self.zoom = (span != Span::all(last)).then_some(span);
    }

    /// Slide the timeline just far enough to show the playhead.
    fn follow(&mut self) {
        let span = self.span();
        let from = span.from.min(self.frame).max(self.frame - span.frames);
        self.look_at(Span { from, ..span });
    }

    fn zoom_by(&mut self, times: f32) {
        let span = self.span();
        let seen = (span.from..=span.to()).contains(&self.frame);
        let at = if seen {
            self.frame
        } else {
            span.from + span.frames / 2.0
        };
        self.look_at(span.zoom(times, at, self.document().last_frame()));
    }

    /// Do one thing.
    pub fn act(&mut self, act: Act) {
        if self.game.is_some() {
            return self.play_act(act);
        }
        if self.maker.is_some() {
            return self.maker_act(act);
        }
        if self.huds.is_some() {
            return self.hud_act(act);
        }
        if self.someone.is_some() {
            return self.person_act(act);
        }
        // Enter is only for a shape that is being made.
        if let Act::Shape(_) | Act::Person(_) | Act::Huds(_) = act {
            return;
        }
        if self.is_still() && !is_for_still(&act) {
            return;
        }
        if self.starting
            && !matches!(
                act,
                Act::New
                    | Act::Open
                    | Act::Begin(_)
                    | Act::StartPicture(..)
                    | Act::Import
                    | Act::Cancel
            )
        {
            return;
        }
        self.returned = false;
        let typing = matches!(act, Act::Type(..) | Act::Submit(..));
        // The rest of a click or drag belongs to its press, and leaves what that
        // said.
        let pointer = match &act {
            Act::Viewport(e)
            | Act::Timeline(e)
            | Act::Aim(e)
            | Act::Swatch(e)
            | Act::Paint(e)
            | Act::Carry(_, e)
            | Act::StartPicture(_, e) => Some(e.kind),
            _ => None,
        };
        let is_hover = pointer == Some(PointerKind::Hover);
        let hears = match act {
            Act::HearSoundOf(moment) => Some(moment),
            _ => None,
        };
        self.hearing &= is_hover;
        let same = pointer.is_some_and(|kind| kind != PointerKind::Press);
        if !typing && !same {
            self.status.clear();
            // Clicking away from a field accepts it, as Enter does.
            if let Some((field, text)) = self.draft.take() {
                if !matches!(act, Act::Cancel) {
                    self.submit(field, text);
                    self.draft = None;
                    self.keep_playhead();
                }
            }
        }
        // Turning the view or scrubbing to find the other object is fine.
        if !is_hover && !matches!(act, Act::Viewport(_) | Act::Timeline(_) | Act::Select(_)) {
            self.attaching = false;
        }
        // A shortcut can arrive in the middle of a drag.
        if !is_hover
            && !matches!(
                act,
                Act::Viewport(_)
                    | Act::Timeline(_)
                    | Act::Aim(_)
                    | Act::Carry(..)
                    | Act::SlideMorph(..)
                    | Act::SlideLook(..)
                    | Act::Cancel
                    | Act::Undo
            )
        {
            self.finish_drag();
        }
        match act {
            Act::New => self.leave_for(Next::New),
            Act::Open => self.leave_for(Next::Open),
            Act::Leave(what) => self.leave(what),
            Act::Begin(start) => self.turn_to(start.editor()),
            Act::StartPicture(start, event) => {
                if event.kind == PointerKind::Release {
                    self.turn_to(start.editor());
                }
            }
            Act::Work(work) => self.set_work(work),
            Act::Show(extra) => {
                let shows = match extra {
                    Extra::More => &mut self.shows_more,
                    Extra::Details => &mut self.shows_details,
                    Extra::Keys => &mut self.shows_keys,
                };
                *shows = !*shows;
            }
            Act::Browse(section) => self.shelf.section = section,
            Act::Add(thing) => self.add(thing),
            Act::Carry(thing, event) => self.carry(thing, event),
            Act::MakeShape => self.make_shape(),
            Act::MakePerson => self.make_person(),
            Act::ChangePerson => self.change_person(),
            // Only while someone is made.
            Act::Person(_) => {}
            Act::ChangeShape => self.change_shape(),
            Act::ChangeKept(index) => self.change_kept(index),
            Act::Keep => self.keep_selected(),
            Act::KeepAll => {
                if self.object().is_none() {
                    self.select_everything();
                }
                self.keep_selected();
            }
            Act::Forget(index) => self.forget(index),
            Act::Shape(_) | Act::Huds(_) => {}
            Act::Unfold(id) => {
                if !self.unfolded.remove(&id) {
                    self.unfolded.insert(id);
                }
            }
            Act::AlsoSelect(id) => self.toggle(id),
            Act::SelectAll => self.select_everything(),
            Act::Hud => self.make_hud(),
            Act::Duplicate => self.duplicate(),
            Act::Copy => self.copy(),
            Act::Paste => self.paste(),
            Act::Drop => self.put_down(),
            Act::Snap => self.toggle_snap(),
            Act::NextStep => self.next_step(),
            Act::Hole(hole) => self.edit_each(|id| Edit::SetHole(id, hole)),
            Act::ShowHoles => self.print.hides_holes = !self.print.hides_holes,
            Act::Printer(printer) => self.edit(Edit::SetPrinter(Some(printer))),
            Act::Fix(at) => self.fix(at),
            Act::ShowTrouble(at) => self.show_trouble(at),
            Act::ShowPrint => self.select(None),
            Act::Print(file) => self.ask_for_print(file),
            Act::Import => self.choose(Wanted::Model),
            Act::Borrow => {
                if let Some(id) = self.object().map(Object::id) {
                    self.choose(Wanted::Animations(id));
                }
            }
            Act::Attach => {
                self.pause();
                self.attaching = self.object().is_some();
            }
            Act::Detach => self.attach(None),
            Act::Plant(planted) => {
                self.pause();
                let frame = self.on_frame();
                if let Some(id) = self.object().map(Object::id) {
                    self.edit(Edit::Plant { id, planted, frame });
                }
            }
            Act::Joint(joint) => {
                self.pause();
                let frame = self.on_frame();
                if let Some(id) = self.object().map(Object::id) {
                    self.edit(Edit::SetJoint { id, joint, frame });
                }
            }
            Act::Perform { clip, repeat } => {
                self.pause();
                let frame = self.on_frame();
                if let Some(id) = self.object().map(Object::id) {
                    self.edit(Edit::Perform {
                        id,
                        clip,
                        frame,
                        repeat,
                    });
                    self.key = None;
                    self.on_sound = false;
                    let blocks = self.document().blocks(id).iter();
                    self.block = blocks.map(|b| b.id).max_by_key(|id| id.0);
                }
            }
            Act::Model(act) => self.step_act(act),
            Act::Delete if self.model.step.is_some() => self.step_act(StepAct::Remove),
            Act::Delete => self.delete(),
            Act::RemoveBlock => {
                if let Some(id) = self.block {
                    self.edit(Edit::RemoveBlock(id));
                }
            }
            Act::Cancel if self.starting && self.next.is_none() => {
                // Only when there is something to go back to.
                self.starting = self.document() == &Document::default();
            }
            Act::Cancel if self.drag.is_none() && !self.attaching && self.leave_model() => {}
            Act::Cancel => self.cancel_drag(),
            Act::Undo => {
                // Undo in a drag gives the drag up.
                if self.drag.is_some() {
                    self.cancel_drag();
                } else {
                    self.project.undo();
                }
            }
            Act::Redo => self.project.redo(),
            Act::Save => self.save(),
            Act::Export => self.export(),
            Act::ExportGame => self.ask_for_game(),
            Act::Heard => self.told = None,
            Act::Mode(mode) => {
                self.mode = mode;
                self.hover = None;
                self.model.over = None;
                self.model.rib = None;
                match mode {
                    Mode::Pose => self.work = Work::Animate,
                    Mode::Draw | Mode::Erase | Mode::Push | Mode::Bevel | Mode::Sketch => {
                        self.work = Work::Build;
                    }
                    Mode::Handles(_) => {}
                }
            }
            Act::Select(Pick::Object(id)) if self.level.held.shift && !self.attaching => {
                self.toggle(id);
            }
            Act::Select(pick) => self.pick(Some(pick)),
            Act::Type(field, text) => {
                // Moving on to another field accepts the last one.
                if let Some((last, text)) = self.draft.take().filter(|(f, _)| *f != field) {
                    self.submit(last, text);
                }
                self.draft = Some((field, text));
            }
            Act::Submit(field, text) => self.submit(field, text),
            Act::ToggleKey(channel) => self.toggle_key(channel),
            Act::Role(role) => self.edit_each(|id| Edit::SetRole(id, role)),
            Act::PlaceCamera => self.place_camera(),
            Act::RemoveCamera => self.edit(Edit::RemoveCamera),
            Act::LookThrough => self.through = !self.through,
            Act::KeyAll => self.key_all(),
            Act::Ease(ease) => self.set_ease(ease),
            Act::Motion(motion) => self.start_motion(motion),
            Act::StandStill => self.stand_still(),
            Act::ResetLight => self.edit(Edit::SetLight(self.document().first_light())),
            Act::Sky(kind) => self.edit(Edit::PickSky(kind)),
            Act::SlideLook(which, amount) => self.slide_look(which, amount),
            Act::ResetLook => self.reset_look(),
            Act::ViewMode(mode) => self.view_mode = mode,
            Act::NextViewMode => {
                let idx = ViewMode::ALL
                    .iter()
                    .position(|m| *m == self.view_mode)
                    .unwrap_or(0);
                self.view_mode = ViewMode::ALL[(idx + 1) % ViewMode::ALL.len()];
            }
            Act::ToggleSsr => {
                let next = if self.document().ssr_strength() > 0.0 {
                    0.0
                } else {
                    0.7
                };
                self.edit(Edit::SetSsr(next));
            }
            Act::ToggleFog => {
                let next = self.document().fog().is_none().then(Fog::default);
                self.edit(Edit::SetFog(next));
            }
            Act::ToggleTerrain => {
                let next = self
                    .document()
                    .terrain()
                    .is_none()
                    .then(Terrain::studio_default);
                self.edit(Edit::SetTerrain(next));
            }
            Act::CyclePost => {
                let next = match (self.post_preset_index() + 1) % 4 {
                    1 => PostProcess::cinematic(),
                    2 => PostProcess::portrait_dof(self.seen().distance),
                    3 => PostProcess::vintage(),
                    _ => PostProcess::neutral(),
                };
                self.edit(Edit::SetPost(next));
            }
            Act::CycleMaterial => {
                let targets = self.paintable_selection();
                if !targets.is_empty() {
                    let next = self.selected_material_preset().next();
                    let edit = if targets.len() == 1 {
                        Edit::SetMaterial(targets[0], next)
                    } else {
                        Edit::All(
                            targets
                                .into_iter()
                                .map(|id| Edit::SetMaterial(id, next))
                                .collect(),
                        )
                    };
                    self.edit(edit);
                }
            }
            Act::CycleLights => {
                let next = LightingRig::match_lights(self.document().lights())
                    .map_or(LightingRig::SunOnly, LightingRig::next);
                let lights = next.lights(self.seen().target);
                self.edit(Edit::SetLights(lights));
            }
            Act::Aim(event) => self.aim(event),
            Act::Size(size) => self.edit(Edit::SetSize(size)),
            Act::Swatch(event) => {
                let index = crate::palette::at(event.at, PENS.len());
                let color = index.and_then(|i| read_color(PENS[i]));
                if let (Some(color), PointerKind::Press) = (color, event.kind) {
                    self.pen = color;
                    self.mode = Mode::Draw;
                }
            }
            Act::Paint(event) => {
                let index = crate::palette::at(event.at, PENS.len());
                let color = index.and_then(|i| read_color(PENS[i]));
                if let (Some(color), PointerKind::Press) = (color, event.kind) {
                    self.edit(self.recolor(color));
                }
            }
            Act::Widen(times) => {
                let width = (self.pen_width * times).round();
                self.pen_width = width.clamp(*PEN_WIDTHS.start(), *PEN_WIDTHS.end());
            }
            Act::EraseDrawings => self.erase(),
            Act::Play => {
                if self.playing {
                    self.pause();
                } else {
                    self.playing = true;
                }
            }
            Act::PlayMode => self.start_game(),
            // There is no game now.
            Act::PlayAgain => {}
            Act::Start => {
                self.go_to(0);
                self.follow();
            }
            Act::Zoom(times) => self.zoom_by(times),
            Act::ShowAll => self.zoom = None,
            Act::Look => {
                if let Some(target) = self.handled().map(|p| p.cube.position) {
                    self.step_out();
                    self.camera.target = target;
                }
            }
            Act::Step(by) => {
                let to = self.on_frame().saturating_add_signed(by);
                self.go_to(to);
                self.follow();
            }
            Act::Viewport(event) => self.viewport(event),
            Act::Timeline(event) => self.timeline(event),
            Act::AddSound => {
                self.choose(Wanted::Sound);
            }
            Act::RemoveSound => self.edit(Edit::RemoveSound),
            Act::HearSoundOf(_) => self.pause(),
            Act::ChooseSoundOf(moment) => {
                self.choose(Wanted::SoundOf(moment));
            }
            Act::UsualSoundOf(moment) => self.edit(Edit::SetSoundOf(moment, None)),
            Act::PickMorph(shape) => self.pick_morph(shape),
            Act::FindMorph(find) => self.find_morph(find),
            Act::SlideMorph(shape, weight) => self.slide_morph(shape, weight),
            // That ended the drag already.
            Act::LetGo => {}
        }
        self.keep_playhead();
        self.keep_selection_real();
        self.follow_shapes(false);
        self.check_print();
        self.sound_out();
        // That was silenced just now.
        if let Some(moment) = hears {
            self.hear(moment);
            self.hearing = true;
        }
        self.show();
    }

    /// Have the sound do what the picture does. One that is being dragged goes on
    /// from where it was, and is heard in its new place when it is let go of.
    fn sound_out(&mut self) {
        if !self.playing && !self.hearing {
            self.voice.stop();
        } else if self.playing && !self.project.is_dragging() {
            let document = self.project.document();
            let fps = f64::from(document.fps());
            let end = f64::from(document.last_frame()) / fps;
            let from = f64::from(self.frame) / fps;
            self.voice.play(document.sound(), from, end);
        }
    }

    pub(crate) fn show(&self) {
        let maker = || self.maker.as_ref().map(Maker::scene);
        let who = || self.someone.as_ref().map(|who| who.scene());
        let game = self.game.as_ref().map(Game::scene);
        let hud = || self.huds.as_ref().map(|huds| huds.scene());
        let game = game.or_else(maker).or_else(hud).or_else(who);
        let scene = game.unwrap_or_else(|| self.scene());
        // The scene is plain data, so a panic elsewhere can't leave it broken.
        *self.shown.lock().unwrap_or_else(|e| e.into_inner()) = scene;
    }

    /// Stay at the same time when the frame rate changes, and before the end.
    fn keep_playhead(&mut self) {
        let fps = self.document().fps();
        if fps != self.fps {
            let times = fps as f32 / self.fps as f32;
            self.frame *= times;
            self.zoom = self.zoom.map(|span| Span {
                from: span.from * times,
                frames: span.frames * times,
            });
            if !self.playing {
                self.frame = self.frame.round();
            }
            self.fps = fps;
        }
        self.frame = self.frame.min(self.document().last_frame() as f32);
        // A new length can leave it past the end.
        self.look_at(self.span());
    }

    /// Undo, delete and a new length can take away what was selected.
    fn keep_selection_real(&mut self) {
        self.keep_several_real();
        self.attaching &= self.object().is_some();
        let blocks = self.blocks().iter().map(|b| b.id);
        self.block = self.block.filter(|id| blocks.clone().any(|b| b == *id));
        self.on_sound &= self.document().sound().is_some();
        self.through &= self.document().camera().is_some();
        let shapes = self.morphs().len();
        self.face.shape = self.face.shape.filter(|shape| *shape < shapes);
        let mut unfolded = std::mem::take(&mut self.unfolded);
        unfolded.retain(|id| self.document().object(*id).is_some());
        self.unfolded = unfolded;
        self.key = self.key.filter(|(channel, frame)| {
            *frame <= self.document().last_frame() && self.ease_of(*channel, *frame).is_some()
        });
    }

    /// Select it, or attach the selected object to it when that is what the
    /// pick is for.
    fn pick(&mut self, pick: Option<Pick>) {
        match (std::mem::take(&mut self.attaching), pick) {
            (true, Some(Pick::Object(to))) => self.attach(Some(to)),
            // A click beside everything doesn't lose the selection.
            (true, None) => self.attaching = true,
            _ => self.select(pick),
        }
    }

    fn attach(&mut self, to: Option<ObjectId>) {
        self.pause();
        let frame = self.on_frame();
        self.edit_tops(|id| Edit::Attach { id, to, frame });
        // It says there what it is on now.
        self.shows_more = true;
    }

    pub(crate) fn select(&mut self, pick: Option<Pick>) {
        self.selected = pick;
        self.shelf.keep_as = None;
        self.shows_keys = false;
        self.model.step = None;
        self.model.rib = None;
        self.model.over = None;
        self.select_one();
        // Or Delete would take a key when the object was picked last.
        self.key = None;
        self.block = None;
        self.on_sound = false;
        self.hover = None;
        self.face = face::Face::default();
        self.show_lane();
    }

    pub(crate) fn pause(&mut self) {
        self.playing = false;
        self.frame = self.on_frame() as f32;
    }

    fn go_to(&mut self, frame: u32) {
        self.playing = false;
        self.frame = frame.min(self.document().last_frame()) as f32;
    }

    pub(crate) fn report(&mut self, result: Result<(), EditError>) {
        if let Err(error) = result {
            self.status = error.to_string();
        }
    }

    pub(crate) fn edit(&mut self, edit: Edit) {
        let result = self.project.edit(edit);
        self.report(result);
    }

    pub(crate) fn preview(&mut self, edit: Edit) {
        let result = self.project.preview(edit);
        self.report(result);
    }

    /// The animations of the character that is selected, with how long they are.
    /// Its first bone stands for all of it.
    pub(crate) fn clips(&self) -> Vec<(String, f32)> {
        let clips = self
            .first_bone()
            .map_or(Vec::new(), |o| self.document().clips(o.id()));
        let clips = clips
            .into_iter()
            .map(|(name, long)| (name.to_owned(), long));
        clips.collect()
    }

    /// What is selected, if it isn't on a bone.
    fn first_bone(&self) -> Option<&Object> {
        self.object().filter(|o| {
            let on = o.parent().and_then(|on| self.document().object(on));
            on.is_none_or(|on| on.shape != Shape::Bone)
        })
    }

    /// The shapes that the face of the character that is selected can take.
    pub(crate) fn morphs(&self) -> Vec<&str> {
        let whole = self.first_bone();
        whole.map_or(Vec::new(), |o| self.document().morphs(o.id()))
    }

    /// The animations on the timeline of the character that a selected bone is of.
    pub(crate) fn blocks(&self) -> &[Block] {
        let id = self.object().map(Object::id);
        id.map_or(&[], |id| self.document().blocks(id))
    }

    /// Whether the first bone of a character is selected, which stands for all of
    /// it. One bone alone can't do what another character does.
    pub(crate) fn is_character(&self) -> bool {
        let objects = self.document().objects();
        self.object().is_some_and(|object| {
            let on = object.parent().and_then(|on| self.document().object(on));
            let mut bones = objects.iter().filter(|o| o.shape == Shape::Bone);
            object.shape == Shape::Bone
                && on.is_none_or(|on| on.shape != Shape::Bone)
                && bones.any(|o| o.parent() == Some(object.id()))
        })
    }

    /// Objects that aren't part of another.
    fn whole(&self) -> impl Iterator<Item = &Object> {
        let objects = self.document().objects().iter();
        objects.filter(|o| o.parent().is_none())
    }

    pub(crate) fn next_color(&self) -> Color {
        let color = COLORS[self.whole().count() % COLORS.len()];
        read_color(color).unwrap_or(Color::WHITE)
    }

    /// `kind`, with a number after it when something is called that, or is going to
    /// be.
    pub(crate) fn free_name(&self, kind: &str, taken: &HashSet<String>) -> String {
        let names: Vec<&str> = self
            .document()
            .objects()
            .iter()
            .map(|o| o.name.as_str())
            .collect();
        (1..)
            .map(|n| {
                if n == 1 {
                    kind.into()
                } else {
                    format!("{kind} {n}")
                }
            })
            .find(|name: &String| !names.contains(&name.as_str()) && !taken.contains(name))
            .unwrap_or_default()
    }

    /// Ask for a file.
    pub(crate) fn choose(&mut self, wanted: Wanted) {
        self.pause();
        self.choosing = true;
        self.wanted = Some(wanted);
        self.wake.wake();
    }

    /// What was chosen, or `None` when it was called off.
    pub(crate) fn chosen(&mut self, path: Option<&Path>) {
        let Some((wanted, path)) = self.wanted.take().zip(path) else {
            self.next = None;
            return;
        };
        match wanted {
            Wanted::Model => self.import(path),
            Wanted::Animations(id) => self.borrow(id, path),
            Wanted::Sound => self.add_sound(path),
            Wanted::SoundOf(moment) => self.set_sound_of(moment, path),
            Wanted::Game => self.export_game(path),
            Wanted::Scene => self.open_file(path),
            Wanted::Place => self.save_as(path),
            Wanted::Print(file) => self.save_print(path, file),
            Wanted::Clothes => self.wear_file(path),
            Wanted::Picture(part, which) => self.use_picture(path, part, which),
            Wanted::PersonFile => self.save_person(path),
            Wanted::Hud => self.take_hud(path),
            Wanted::HudPlace => self.save_hud_as(path),
            Wanted::HudPicture => self.take_hud_picture(path),
        }
    }

    /// Files that were dropped into the window.
    pub(crate) fn dropped(&mut self, path: &Path) {
        if self.is_in_play_mode() || self.maker.is_some() {
            return;
        }
        if self.someone.is_some() {
            return self.dropped_on_person(path);
        }
        if is_hud(path) {
            return self.take_hud(path);
        }
        if self.huds.is_some() {
            return self.take_hud_picture(path);
        }
        let end = path.extension().unwrap_or_default().to_string_lossy();
        match end.to_lowercase().as_str() {
            "json" => self.leave_for(Next::File(path.to_owned())),
            "wav" | "mp3" | "m4a" | "aac" => self.add_sound(path),
            _ => self.import(path),
        }
    }

    /// Go on with something else, once nothing is lost by that.
    fn leave_for(&mut self, next: Next) {
        // On the way out they were given up already.
        if self.is_changed() && !self.starting {
            self.next = Some(next);
        } else {
            self.turn_page(next);
        }
    }

    fn turn_page(&mut self, next: Next) {
        self.next = None;
        match next {
            Next::New => self.starting = true,
            Next::Open => self.choose(Wanted::Scene),
            Next::File(path) => self.open_file(&path),
        }
    }

    /// Answer what is to become of changes.
    fn leave(&mut self, what: Leave) {
        match what {
            Leave::Stay => self.next = None,
            Leave::Discard => {
                if let Some(next) = self.next.take() {
                    // Going back from the choice brings what there is back.
                    self.turn_page(next);
                }
            }
            Leave::Save => {
                self.save();
                self.after_saving();
            }
        }
    }

    /// Go on, when that is what the file was saved for.
    fn after_saving(&mut self) {
        if !self.is_changed() {
            if let Some(next) = self.next.take() {
                self.turn_page(next);
            }
        }
    }

    fn open_file(&mut self, path: &Path) {
        if is_hud(path) {
            return self.take_hud(path);
        }
        match Self::open(path) {
            Ok(editor) => self.turn_to(editor),
            Err(error) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.status = format!("Can't open {name}: {error}");
            }
        }
    }

    fn set_work(&mut self, work: Work) {
        self.work = work;
        self.model.step = None;
        let fits = match self.mode {
            Mode::Handles(_) => true,
            Mode::Pose => work == Work::Animate,
            _ => work == Work::Build,
        };
        if !fits {
            self.mode = Mode::Handles(Tool::Move);
        }
    }

    /// Give the character that `id` is a bone of the animations in the `.glb` or
    /// `.fbx` file at `path`. The status line says when that can't be done.
    pub fn borrow(&mut self, id: ObjectId, path: &Path) {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let name: String = name.chars().take(80).collect();
        let before = self.document().clips(id).len();
        let added = Motions::open(path).and_then(|motions| {
            let motions = Arc::new(motions);
            let name = name.clone();
            let borrow = Edit::Borrow { id, name, motions };
            self.project.edit(borrow).map_err(|e| e.to_string())
        });
        self.status = match (added, self.document().clips(id).len() - before) {
            (Err(error), _) => format!("Can't use {name}: {error}"),
            (Ok(()), 0) => format!("{name} was there already"),
            (Ok(()), 1) => format!("Got an animation from {name}"),
            (Ok(()), count) => format!("Got {count} animations from {name}"),
        };
        self.show();
    }

    /// Put the sound in the `.wav`, `.mp3` or `.m4a` file at `path` on the timeline,
    /// at the playhead and in place of the one there. The status line says when
    /// that can't be done.
    pub fn add_sound(&mut self, path: &Path) {
        self.finish_drag();
        self.pause();
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let name: String = name.chars().take(80).collect();
        let read = std::fs::read(path).map_err(|e| e.to_string());
        let added = read.and_then(Sound::read).and_then(|sound| {
            self.start_with_it();
            let start = self.frame / self.document().fps() as f32;
            let sound = Arc::new(sound);
            let name = name.clone();
            let add = Edit::AddSound { name, sound, start };
            self.project.edit(add).map_err(|e| e.to_string())
        });
        self.status = match added {
            Ok(()) => {
                self.work = Work::Animate;
                self.key = None;
                self.block = None;
                self.on_sound = true;
                self.cut_note().unwrap_or_default().into()
            }
            Err(error) => format!("Can't use {name}: {error}"),
        };
        self.sound_out();
        self.show();
    }

    /// What to say when some of the sound is after the end.
    fn cut_note(&self) -> Option<&'static str> {
        let document = self.document();
        let seconds = document.last_frame() as f32 / document.fps() as f32;
        let end = document.sound()?.cue().end();
        // Its end is seldom right on a frame.
        (end > seconds + 0.5 / document.fps() as f32)
            .then_some("The sound is longer than the video, and is cut at its end")
    }

    pub(crate) fn sound(&self) -> Option<&SoundTrack> {
        self.document().sound()
    }

    /// Add the model in the `.glb` or `.fbx` file at `path`. The status line says
    /// when that can't be done.
    pub fn import(&mut self, path: &Path) {
        if self.prints() {
            self.status = "Models from a file can't be printed yet".into();
            return;
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let name: String = name.chars().take(80).collect();
        let model = match Model::open(path) {
            Ok(model) => Arc::new(model),
            Err(error) => {
                self.status = format!("Can't import {name}: {error}");
                return;
            }
        };
        self.start_with_it();
        // To the right of everything, since a model can be as wide as it likes.
        let cubes = self.scene().cubes;
        let corners = cubes
            .iter()
            .filter(|c| c.shape != Shape::Plane)
            .flat_map(|cube| {
                let half = cube.model().transform_vector3(Vec3::ONE).abs() * 0.5;
                [cube.position.x + half.x]
            });
        let right = corners.reduce(f32::max);
        let at = right.map_or(0.0, |right| right + 0.3 + model.size().x * 0.5);
        self.status = match model.clips().len() {
            _ if !model.has_pictures() => {
                format!("{name} is missing pictures. They have to be beside its file")
            }
            0 => String::new(),
            1 => format!("{name} came with an animation"),
            count => format!("{name} came with {count} animations"),
        };
        let name = self.free_name(&name, &HashSet::new());
        let added = self.project.add_model(model, name, Vec3::X * at);
        self.show_added(added);
        self.show();
    }

    fn show_added(&mut self, added: Result<ObjectId, EditError>) {
        match added {
            Ok(id) => self.select(Some(Pick::Object(id))),
            Err(error) => self.report(Err(error)),
        }
    }

    pub(crate) fn add_plane(&mut self) {
        let shape = Shape::Plane;
        let mut object = Object::new(shape.clone(), shape_name(&shape), self.next_color());
        let middle = object.position.at(0.0);
        object.name = self.free_name(&object.name, &HashSet::new());
        let object = object.at({
            // Under the others, and above any plane still where it was added.
            let mut at = middle;
            let frame = self.frame;
            while self
                .whole()
                .any(|o| o.shape == shape && o.position.at(frame).y == at.y)
            {
                at.y += middle.y;
            }
            at
        });
        let added = self.project.add(object);
        self.show_added(added);
    }

    fn delete(&mut self) {
        if let (None, Some(id)) = (self.key, self.block) {
            return self.edit(Edit::RemoveBlock(id));
        }
        if self.key.is_none() && self.on_sound {
            return self.edit(Edit::RemoveSound);
        }
        let edit = match (self.key, self.selected) {
            (Some((channel, frame)), _) => self.track_edit(channel, TrackEdit::RemoveKey(frame)),
            (None, Some(Pick::Object(_))) => return self.edit_tops(Edit::Remove),
            (None, Some(Pick::Camera)) => self.document().camera().map(|_| Edit::RemoveCamera),
            (None, _) => None,
        };
        if let Some(edit) = edit {
            self.edit(edit);
        }
    }

    /// Write the file, or ask where it goes when it has none.
    pub(crate) fn save(&mut self) {
        match self.path.clone() {
            Some(path) => self.save_to(path),
            None => self.choose(Wanted::Place),
        }
    }

    fn save_as(&mut self, path: &Path) {
        let mut path = path.to_owned();
        let has_end = path.extension().is_some_and(|end| end == "json");
        if !has_end {
            let mut name = path.file_name().unwrap_or_default().to_owned();
            name.push(SCENE);
            path.set_file_name(name);
            // Nobody was asked about this one.
            if path.exists() {
                self.next = None;
                self.status = format!("Can't save: there is a {} already", path.display());
                return;
            }
        }
        self.save_to(path);
        self.after_saving();
    }

    fn save_to(&mut self, path: PathBuf) {
        match file::write(&path, self.document()) {
            Ok(()) => {
                self.status = format!("Saved {}", path.display());
                self.path = Some(path);
                self.saved = self.document().clone();
                self.adopt_shapes();
            }
            Err(error) => {
                self.next = None;
                self.status = format!("Can't save: {error}");
            }
        }
    }

    /// The question where this scene goes.
    pub(crate) fn save_dialog(&self) -> FileDialog {
        let name = if self.prints() { "My print" } else { "My game" };
        FileDialog::save()
            .title("Save the scene")
            .file_name(format!("{name}{SCENE}"))
    }

    /// What this scene is called, by its file.
    pub(crate) fn called(&self) -> String {
        self.beside().1.unwrap_or_else(|| "Untitled".into())
    }

    fn export(&mut self) {
        if let Some(export) = &self.export {
            export.cancel();
            return;
        }
        let (folder, name) = self.beside();
        let name = name.unwrap_or_else(|| "untitled".into());
        let shot = Shot {
            document: self.document().clone(),
            view: self.seen(),
            background: crate::theme().color(rndr_ui::Token::Canvas),
        };
        self.percent = 0;
        let wake = Arc::clone(&self.wake);
        self.export = Some(Export::start(shot, folder, name, wake));
    }

    /// Where exports go: the whole path of the file's folder, since a message is how
    /// to find them. And what they are called, when there is a file.
    pub(crate) fn beside(&self) -> (PathBuf, Option<String>) {
        let path = self.path.as_deref();
        let folder = match path.and_then(Path::parent) {
            Some(folder) if folder != Path::new("") => folder,
            _ => Path::new("."),
        };
        let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_owned());
        let name = path.and_then(Path::file_name).map(|name| {
            let name = name.to_string_lossy();
            let name = name.strip_suffix(".json").unwrap_or(&name);
            name.strip_suffix(".motion").unwrap_or(name).to_owned()
        });
        (folder, name)
    }

    /// Who is played in this scene, as play mode has it.
    fn played(&self) -> Option<ObjectId> {
        Some(Game::new(self.document(), Some(self.cast()?), 0.0)?.player())
    }

    /// Who the first player is: the first that is there for that. Without any it is what
    /// is selected or else what comes first, but never the floor.
    pub(crate) fn cast(&self) -> Option<ObjectId> {
        let document = self.document();
        let mut objects = document.objects().iter().map(Object::id);
        let hero = objects.find(|id| document.role(*id) == Role::Hero);
        let selected = self.object().map(|o| document.whole(o.id()));
        let mut others = selected.into_iter().chain(self.whole().map(Object::id));
        let can = |id: &ObjectId| document.role(*id).is_solid() && !self.is_floor(*id);
        hero.map(|id| document.whole(id))
            .or_else(|| others.find(can))
    }

    fn ask_for_game(&mut self) {
        self.told = None;
        if self.export.is_some() {
            return;
        }
        if self.played().is_none() {
            self.status = NOBODY.into();
            return;
        }
        self.choose(Wanted::Game);
    }

    /// Whether there is someone to play as.
    #[cfg(test)]
    pub(crate) fn has_player(&self) -> bool {
        !self.is_still() && self.played().is_some()
    }

    /// The question where a game goes.
    pub(crate) fn game_dialog(&self) -> FileDialog {
        let (folder, name) = self.beside();
        let name = name.unwrap_or_else(|| "My game".into());
        FileDialog::save()
            .title("Make a game that plays without the studio")
            .file_name(System::HERE.file_name(&name))
            .directory(folder)
    }

    /// Make a game of the scene as it is now, at `path`. What came of it shows when
    /// it is done.
    pub fn export_game(&mut self, path: &Path) {
        if self.export.is_some() {
            return;
        }
        let package = self
            .played()
            .ok_or_else(|| NOBODY.to_owned())
            .and_then(|player| Package::new(path, self.document().to_play(), player));
        match package {
            Ok(package) => {
                self.status = "Making the game…".into();
                self.percent = 0;
                let wake = Arc::clone(&self.wake);
                self.export = Some(Export::game(package, wake));
            }
            Err(error) => self.told = Some(format!("Can't export the game. {error}")),
        }
    }

    /// Whether [`Self::follow_export`] would change what is shown.
    pub(crate) fn has_export_news(&self) -> bool {
        let export = self.export.as_ref();
        export.is_some_and(|e| e.is_finished() || e.percent() != self.percent)
    }

    pub(crate) fn follow_export(&mut self) {
        let Some(export) = self.export.take_if(|e| e.is_finished()) else {
            self.percent = self.export.as_ref().map_or(0, Export::percent);
            return;
        };
        let cancelled = export.is_cancelled();
        self.status = match export.join() {
            Ok(Exported::Game(told)) => {
                self.told = Some(told);
                String::new()
            }
            Ok(Exported::Video(path)) => format!("Exported {}", path.display()),
            Ok(Exported::Pictures(path)) => format!(
                "Exported pictures{} to {}. Install ffmpeg to get a video",
                if path.join("sound.wav").exists() {
                    " and the sound"
                } else {
                    ""
                },
                path.display()
            ),
            Err(_) if cancelled => "Export cancelled".into(),
            Err(error) => format!("Can't export: {error}"),
        };
    }

    /// The last message, or how far an export is.
    pub(crate) fn status(&self) -> String {
        match &self.export {
            Some(export) if export.is_cancelled() => "Cancelling…".into(),
            Some(_) if self.status.is_empty() => format!("Exporting {}%", self.percent),
            _ => self.status.clone(),
        }
    }

    /// The change that what was typed asks for, if it makes sense.
    fn read(&self, field: Field, text: &str) -> Option<Edit> {
        let text = text.trim();
        if field == Field::Volume {
            let volume = text.trim_end_matches('%').trim().parse::<f32>().ok()? / 100.0;
            let cue = self.sound()?.cue();
            return Some(Edit::SetSound(Cue { volume, ..cue }));
        }
        match field {
            Field::Look(which) => return self.read_look(which, text),
            Field::SoundOf(moment) => return self.read_loudness(moment, text),
            Field::Sky(which) => return self.read_sky(which, text),
            Field::Bed(side) => return self.read_bed_side(side, text),
            _ => {}
        }
        if let Field::Video(which) = field {
            let typed: f32 = text.parse().ok()?;
            let [width, height] = self.document().size();
            // Zero is refused, with a message that says what fits.
            let whole = if typed.fract() == 0.0 {
                typed as u32
            } else {
                0
            };
            return Some(match which {
                VideoNumber::Length => {
                    Edit::SetLastFrame((typed * self.document().fps() as f32).round() as u32)
                }
                VideoNumber::FrameRate => Edit::SetFps(whole),
                VideoNumber::Width => Edit::SetSize([whole, height]),
                VideoNumber::Height => Edit::SetSize([width, whole]),
            });
        }
        let light = self.document().light();
        if let Field::Light(which) = field {
            let typed: f32 = text.parse().ok()?;
            let [around, up] = light.angles();
            return Some(Edit::SetLight(match which {
                LightNumber::Around => light.at_angles([typed, up]),
                LightNumber::Up => light.at_angles([around, typed.clamp(-90.0, 90.0)]),
                LightNumber::Strength => Light {
                    intensity: typed,
                    ..light
                },
                LightNumber::Fill => Light {
                    ambient: typed,
                    ..light
                },
                LightNumber::Softness => Light {
                    softness: typed,
                    ..light
                },
            }));
        }
        if field == Field::Color && matches!(self.selected, None | Some(Pick::Light)) {
            let color = read_color(text)?;
            return Some(Edit::SetLight(Light { color, ..light }));
        }
        if let Field::Number(channel, axis) = field {
            let mut value = self.track(channel)?.at(self.frame);
            let typed: f32 = text.parse().ok()?;
            value[axis] = typed / self.times(channel, axis);
            if let Channel::Object(property) = channel {
                return self.put(self.object()?.id(), property, value);
            }
            let frame = self.on_frame();
            return self.track_edit(channel, TrackEdit::Set { frame, value });
        }
        if let Field::Morph(shape) = field {
            return self.read(Field::Number(Channel::Morph(shape), 0), text);
        }
        let object = self.object()?;
        let id = object.id();
        Some(match field {
            Field::Name => Edit::Rename(id, text.to_owned()),
            Field::Tall => {
                let [low, high] = self.tall()?;
                let typed: f32 = text.parse().ok()?;
                let at = self.placed()?.joint;
                Edit::Shift(Shift {
                    grow: typed / (high.y - low.y),
                    about: at.with_y(low.y),
                    ..Shift::by(vec![id], Vec3::ZERO, self.on_frame())
                })
            }
            Field::Color => self.recolor(read_color(text)?),
            Field::Joint(axis) => {
                let mut joint = object.joint;
                joint[axis] = text.parse().ok()?;
                let frame = self.on_frame();
                Edit::SetJoint { id, joint, frame }
            }
            _ => return None,
        })
    }

    /// Take what was typed about the pen. It isn't part of the document.
    fn set_pen(&mut self, field: Field, text: &str) -> Option<Result<(), String>> {
        let text = text.trim();
        Some(match field {
            Field::PenColor => read_color(text)
                .map(|color| self.pen = color)
                .ok_or(NOT_A_COLOR.into()),
            Field::PenWidth => {
                let typed = text.parse().ok();
                typed
                    .filter(|width| PEN_WIDTHS.contains(width))
                    .map(|width| self.pen_width = width)
                    .ok_or("The pen's width goes from 1 to 200".into())
            }
            _ => return None,
        })
    }

    /// The lowest and highest corner of the character that is selected.
    pub(crate) fn tall(&self) -> Option<[Vec3; 2]> {
        let id = self.object().filter(|_| self.is_character())?.id();
        self.document().bounds(&[id], self.frame)
    }

    fn submit(&mut self, field: Field, text: String) {
        if let Field::Step(which) = field {
            self.draft = None;
            if self.text(field) != text && self.write_step(which, &text).is_none() {
                self.status = format!("`{}` is not a number", text.trim());
                self.draft = Some((field, text));
            }
            return;
        }
        if field == Field::Keep {
            self.draft = None;
            self.shelf.keep_as = Some(text);
            return;
        }
        let edit = self.read(field, &text);
        // The field already shows this, so there is nothing to change. Editing
        // would round a value whose later digits aren't shown.
        self.draft = None;
        if self.text(field) == text && !(field == Field::Color && self.is_several()) {
            return;
        }
        let result = match (self.set_pen(field, &text), edit) {
            (Some(result), _) => result,
            (None, Some(edit)) => self.project.edit(edit).map_err(|e| e.to_string()),
            (None, None) if matches!(field, Field::Color | Field::Sky(_)) => {
                Err(NOT_A_COLOR.into())
            }
            (None, None) => Err(format!("`{}` is not a number", text.trim())),
        };
        self.status.clear();
        if let Err(error) = result {
            self.status = error;
            self.draft = Some((field, text));
        }
    }

    fn toggle_key(&mut self, channel: Channel) {
        self.pause();
        let frame = self.on_frame();
        let keyed = self.has_key(channel);
        let edit = if keyed {
            TrackEdit::RemoveKey(frame)
        } else {
            TrackEdit::AddKey(frame)
        };
        if let Some(edit) = self.track_edit(channel, edit) {
            self.edit(edit);
            // Show the row it is in.
            match channel {
                Channel::Morph(shape) => self.face.shape = Some(shape),
                Channel::Object(Property::Position) => self.face.shape = None,
                _ => {}
            }
            if !keyed {
                self.key = Some((channel, frame));
            }
        }
    }

    pub(crate) fn has_key(&self, channel: Channel) -> bool {
        let track = self.track(channel);
        track.is_some_and(|t| t.key(self.on_frame()).is_some())
    }

    fn place_camera(&mut self) {
        self.pause();
        let view = self.seen();
        self.edit(Edit::PlaceCamera {
            frame: self.on_frame(),
            position: view.eye(),
            target: view.target,
        });
    }

    /// Go on in the editor's own view from where the camera is.
    pub(crate) fn step_out(&mut self) {
        if let Some(camera) = self.filmed() {
            self.camera = camera;
            self.through = false;
        }
    }

    /// Whether [`Act::KeyAll`] has something to add keys to.
    pub(crate) fn can_key(&self) -> bool {
        let first = self.channels().first().copied();
        first.is_some_and(|channel| self.track(channel).is_some())
    }

    fn key_all(&mut self) {
        if !self.can_key() {
            return;
        }
        self.pause();
        let frame = self.on_frame();
        if self.object().is_some() {
            self.edit_tops(|id| Edit::AddKeys(id, frame));
        } else {
            self.edit(Edit::AddCameraKeys(frame));
        }
    }

    fn set_ease(&mut self, ease: Ease) {
        let Some((channel, frame)) = self.key else {
            return;
        };
        if let Some(edit) = self.track_edit(channel, TrackEdit::SetEase(frame, ease)) {
            self.edit(edit);
        }
    }

    fn erase(&mut self) {
        self.edit_each(Edit::EraseAll);
    }

    fn cancel_drag(&mut self) {
        self.give_up_copy();
        let slides = matches!(
            self.drag,
            Some(Drag::Morph(_) | Drag::Look(_) | Drag::GivenUp)
        );
        self.drag = slides.then_some(Drag::GivenUp);
        self.project.cancel();
    }

    pub(crate) fn finish_drag(&mut self) {
        match self.drag.take() {
            Some(Drag::Model(drag)) => self.finish_model(*drag),
            _ => self.project.commit(),
        }
    }

    pub(crate) fn scene(&self) -> Scene3d {
        let mut scene = self.document().scene(self.frame, self.seen());
        scene.view_mode = self.view_mode;
        self.cut_holes(&mut scene);
        scene
    }

    fn viewport(&mut self, event: PointerEvent) {
        let view = View {
            camera: self.seen(),
            size: event.size,
        };
        let at = event.at;
        match event.kind {
            PointerKind::Hover => {
                self.hover = self.handle(at, view).map(|(axis, ..)| axis);
                self.hover_model(view, at);
            }
            PointerKind::Press => self.press(event, view),
            PointerKind::Drag => self.pull(at, view),
            PointerKind::Release => {
                let under = |editor: &Self| {
                    let hit = editor.scene().pick(view.share(at), view.aspect())?;
                    let object = editor.document().objects().get(hit.cube)?;
                    Some(object.id())
                };
                match self.drag {
                    Some(Drag::Orbit { from: Some(_), .. } | Drag::Hand { press: Some(_), .. })
                        if event.button == PointerButton::Left =>
                    {
                        if !self.attaching && self.click_model(view, at) {
                            self.drag = None;
                            return;
                        }
                        let object = under(self).map(|id| self.clicked(id));
                        self.pick(object.map(Pick::Object));
                    }
                    Some(Drag::Band { from, to: Some(to) }) => self.select_in([from, to], view),
                    Some(Drag::Band { to: None, .. }) => {
                        if let Some(id) = under(self) {
                            self.toggle(self.document().whole(id));
                        }
                    }
                    _ => {}
                }
                self.finish_drag();
            }
            PointerKind::Scroll([_, y]) => {
                self.step_out();
                self.camera.zoom((-y * 0.002).exp());
            }
        }
    }

    fn gizmo(&self, view: View) -> Option<(Property, Gizmo)> {
        let Mode::Handles(tool) = self.mode else {
            return None;
        };
        // They would be in front of what is being picked, or pulled.
        if self.attaching || self.shows_ribs() {
            return None;
        }
        let property = match tool {
            Tool::Move => Property::Position,
            Tool::Rotate => Property::Rotation,
            Tool::Scale => Property::Scale,
        };
        // Its limb decides how it is turned.
        if tool == Tool::Rotate && self.held_by().is_some() && !self.is_several() {
            return None;
        }
        Some((property, Gizmo::new(tool, &self.handled()?, view)))
    }

    /// The handle under `at`. An arrow that lies across what it moves has only its tip,
    /// or someone taken by the chest would go through the floor.
    fn handle(&self, at: [f32; 2], view: View) -> Option<(usize, Property, Gizmo)> {
        let (property, gizmo) = self.gizmo(view)?;
        let axis = gizmo.at(at)?;
        if property == Property::Position && axis != Gizmo::MIDDLE {
            let tip = *gizmo.lines()[axis].last()?;
            if (at[0] - tip[0]).hypot(at[1] - tip[1]) > TIP {
                let hit = self.scene().pick(view.share(at), view.aspect());
                let object = hit.and_then(|hit| self.document().objects().get(hit.cube));
                let whole = object.map(|object| self.document().whole(object.id()));
                if whole.is_some_and(|whole| self.selection().contains(&whole)) {
                    return None;
                }
            }
        }
        Some((axis, property, gizmo))
    }

    fn press(&mut self, event: PointerEvent, view: View) {
        self.finish_drag();
        self.drag = Some(Drag::Orbit {
            last: event.at,
            from: Some(event.at),
            slide: event.button != PointerButton::Left,
        });
        if event.button != PointerButton::Left {
            return;
        }
        if !self.attaching && self.press_model(event, view) {
            return;
        }
        if self.mode.models() {
            return;
        }
        if self.level.held.shift && matches!(self.mode, Mode::Handles(_)) && !self.attaching {
            let from = event.at;
            self.drag = Some(Drag::Band { from, to: None });
            return;
        }
        if self.mode == Mode::Draw {
            let hit = self.scene().pick(view.share(event.at), view.aspect());
            let object = hit.and_then(|h| self.document().objects().get(h.cube));
            if let (Some(hit), Some(object)) = (hit, object) {
                if object.shape == Shape::Bone {
                    return self.report(Err(EditError::NoFace));
                }
                let id = object.id();
                let start = object.pen(hit.face, hit.uv, None);
                self.select(Some(Pick::Object(id)));
                self.pause();
                self.project.begin();
                let ink = Ink {
                    points: vec![start],
                    color: self.pen,
                    width: self.pen_width,
                };
                self.preview(Edit::Draw(id, hit.face, ink.clone()));
                let face = hit.face;
                self.drag = Some(Drag::Ink { id, face, ink });
            }
            return;
        }
        if self.mode == Mode::Pose && !self.attaching {
            let hit = self.scene().pick(view.share(event.at), view.aspect());
            let object = hit.and_then(|h| self.document().objects().get(h.cube));
            let Some((hit, id)) = hit.zip(object.map(Object::id)) else {
                return;
            };
            // Something on its own has nothing to bend, and a floor would come
            // along with the pointer.
            let mut others = self.document().objects().iter();
            if self.whole().any(|o| o.id() == id) && !others.any(|o| o.parent() == Some(id)) {
                return;
            }
            // What moves is what the timeline should show.
            let id = self.document().pulled(id);
            self.select(Some(Pick::Object(id)));
            self.pause();
            self.project.begin();
            self.drag = Some(Drag::Pose {
                id,
                press: Some(event.at),
                from: view.place(event.at, hit.distance),
            });
            return;
        }
        if self.mode == Mode::Erase {
            // As with the pen, a press beside everything turns the view.
            if self
                .scene()
                .pick(view.share(event.at), view.aspect())
                .is_some()
            {
                self.pause();
                self.project.begin();
                self.drag = Some(Drag::Rub {
                    last: event.at,
                    rubs: Vec::new(),
                });
                self.pull(event.at, view);
            }
            return;
        }
        let Some((_, property, gizmo)) = self.handle(event.at, view) else {
            return self.take_by_hand(event.at, view);
        };
        let Some(object) = self.object() else {
            return;
        };
        let id = object.id();
        let value = object.track(property).at(self.frame);
        if let Mode::Handles(tool) = self.mode {
            if self.press_several(event.at, tool, gizmo) {
                return;
            }
        }
        if let Some(grab) = gizmo.grab(event.at, value) {
            self.pause();
            self.project.begin();
            self.drag = Some(Drag::Handle { id, property, grab });
        }
    }

    fn pull(&mut self, at: [f32; 2], view: View) {
        let frame = self.on_frame();
        let scene = self.scene();
        let step = match self.mode {
            Mode::Handles(tool) => self.step(tool),
            _ => None,
        };
        match &mut self.drag {
            Some(Drag::Several(_)) => self.pull_several(at),
            Some(Drag::Model(_)) => self.pull_model(at, view),
            Some(Drag::Hand { .. }) => self.slide_by_hand(at, view),
            Some(Drag::Band { from, to }) => {
                if to.is_some() || (at[0] - from[0]).hypot(at[1] - from[1]) >= CLICK {
                    *to = Some(at);
                }
            }
            Some(Drag::Orbit { last, from, slide }) => {
                if let Some(start) = *from {
                    if (at[0] - start[0]).hypot(at[1] - start[1]) < CLICK {
                        return;
                    }
                    *from = None;
                }
                let moved = [at[0] - last[0], at[1] - last[1]];
                *last = at;
                let slide = *slide;
                self.step_out();
                if slide {
                    let height = view.size[1].max(1.0);
                    self.camera.pan(moved[0] / height, moved[1] / height);
                } else {
                    self.camera.orbit(-moved[0] * ORBIT, moved[1] * ORBIT);
                }
            }
            Some(Drag::Pose { id, press, from }) => {
                if press.is_some_and(|p| (at[0] - p[0]).hypot(at[1] - p[1]) < CLICK) {
                    return;
                }
                *press = None;
                let edit = Edit::Reach {
                    id: *id,
                    from: *from,
                    to: view.place_beside(at, *from),
                    frame,
                };
                let id = *id;
                self.preview(self.moment(&[id], edit));
            }
            Some(Drag::Handle { id, property, grab }) => {
                let (id, property) = (*id, *property);
                let value = grab.drag_by(at, step);
                if let Some(edit) = self.put(id, property, value) {
                    self.preview(edit);
                }
            }
            Some(Drag::Rub { last, rubs }) => {
                let from = std::mem::replace(last, at);
                let way = [at[0] - from[0], at[1] - from[1]];
                let steps = (way[0].hypot(way[1]) / ERASER_STEP).ceil().max(1.0) as u32;
                let count = rubs.len();
                for step in 1..=steps {
                    let along = step as f32 / steps as f32;
                    let at = [from[0] + way[0] * along, from[1] + way[1] * along];
                    let Some(hit) = scene.pick(view.share(at), view.aspect()) else {
                        continue;
                    };
                    let object = self.project.document().objects().get(hit.cube);
                    rubs.extend(object.and_then(|object| {
                        let at = object.pen(hit.face, hit.uv, None);
                        let touches = object.is_drawn(hit.face, at, ERASER);
                        touches.then(|| Rub {
                            id: object.id(),
                            face: hit.face,
                            at,
                            reach: ERASER,
                        })
                    }));
                }
                if rubs.len() > count {
                    let edit = Edit::Rub(rubs.clone());
                    self.preview(edit);
                }
            }
            Some(Drag::Ink { id, face, ink }) => {
                // Off the face, the pen is up until it comes back.
                let hit = scene.pick(view.share(at), view.aspect());
                let on = hit.filter(|h| h.face == *face).and_then(|h| {
                    let object = self.project.document().objects().get(h.cube);
                    let last = ink.points.last().copied();
                    Some(object.filter(|o| o.id() == *id)?.pen(*face, h.uv, last))
                });
                if let Some(point) = on {
                    ink.points.push(point);
                    let edit = Edit::Draw(*id, *face, ink.clone());
                    self.preview(edit);
                }
            }
            _ => {}
        }
    }

    fn aim(&mut self, event: PointerEvent) {
        match event.kind {
            PointerKind::Press => {
                self.finish_drag();
                self.project.begin();
                self.drag = Some(Drag::Aim);
            }
            PointerKind::Drag => {}
            PointerKind::Release => return self.finish_drag(),
            PointerKind::Hover | PointerKind::Scroll(_) => return,
        }
        // Escape can end the drag while the button is still down.
        if matches!(self.drag, Some(Drag::Aim)) {
            let angles = sun::aim(event.at, event.size, self.seen().yaw);
            let light = self.document().light().at_angles(angles);
            self.preview(Edit::SetLight(light));
        }
    }

    fn timeline(&mut self, event: PointerEvent) {
        let timeline = Timeline::new(self.document().last_frame(), self.span(), event.size);
        let lanes = self.lanes();
        let lanes = &lanes[self.first_lane(lanes.len())..];
        let under = timeline.lane_at(event.at).and_then(|at| lanes.get(at));
        // Of the thing in that row, or what is selected when there is none.
        let owner = under.and_then(|lane| match lane.channel {
            Some(Channel::Whole(id)) => Some(Pick::Object(id)),
            Some(Channel::Film) => Some(Pick::Camera),
            _ => None,
        });
        match event.kind {
            PointerKind::Press => {
                self.finish_drag();
                if event.button != PointerButton::Left {
                    self.drag = Some(Drag::Slide(event.at[0]));
                    return;
                }
                let is_name = event.at[0] < crate::timeline::NAMES;
                let key = timeline.key_at(lanes, event.at);
                let block = timeline.block_at(lanes, event.at);
                if let Some(owner) = owner.filter(|_| is_name || key.is_some() || block.is_some()) {
                    self.select_whole(owner);
                    if is_name && key.is_none() && block.is_none() {
                        return;
                    }
                }
                if let Some((channel, from)) = key {
                    self.key = Some((channel, from));
                    self.block = None;
                    self.on_sound = false;
                    self.go_to(from);
                    self.project.begin();
                    self.drag = Some(Drag::Key { channel, from });
                } else if let Some((block, hold)) = block {
                    self.pause();
                    self.key = None;
                    self.on_sound = false;
                    self.block = Some(block.id);
                    self.project.begin();
                    let from = event.at[0];
                    self.drag = Some(Drag::Block { block, hold, from });
                } else if let Some((cue, hold)) = self.sound().and_then(|track| {
                    let cue = track.cue();
                    under.filter(|lane| lane.channel.is_none())?;
                    let hold = timeline.sound_at(cue, self.document().fps(), event.at)?;
                    Some((cue, hold))
                }) {
                    // It can go on playing, as the picture doesn't change.
                    self.key = None;
                    self.block = None;
                    self.on_sound = true;
                    self.project.begin();
                    let from = event.at[0];
                    self.drag = Some(Drag::Sound { cue, hold, from });
                } else {
                    self.key = None;
                    self.block = None;
                    self.on_sound = false;
                    // The names are left of the first frame that shows.
                    let first = self.span().from.ceil() as u32;
                    self.go_to(timeline.frame_at(event.at[0]).max(first));
                    self.drag = Some(Drag::Scrub);
                }
            }
            PointerKind::Drag => {
                let to = timeline.frame_at(event.at[0]);
                match self.drag {
                    Some(Drag::Slide(last)) => {
                        self.drag = Some(Drag::Slide(event.at[0]));
                        self.slide(timeline.frames(event.at[0] - last));
                    }
                    Some(Drag::Scrub) => {
                        self.go_to(to);
                        self.follow();
                    }
                    Some(Drag::Block { block, hold, from }) => {
                        let by = timeline.frames(event.at[0] - from);
                        let last = self.document().last_frame();
                        self.preview(Edit::SetBlock(hold.drag(block, by, last)));
                    }
                    Some(Drag::Sound { cue, hold, from }) => {
                        let by = timeline.frames(event.at[0] - from);
                        let document = self.document();
                        let (last, fps) = (document.last_frame(), document.fps());
                        let whole = document.sound().map_or(0.0, |s| s.sound().seconds());
                        let cue = hold.drag_sound(cue, by, last, fps, whole);
                        self.preview(Edit::SetSound(cue));
                    }
                    Some(Drag::Key { channel, from }) => {
                        let edit = TrackEdit::MoveKey { from, to };
                        if let Some(edit) = self.track_edit(channel, edit) {
                            self.preview(edit);
                        }
                        self.key = Some((channel, to));
                        self.go_to(to);
                        self.follow();
                    }
                    _ => {}
                }
            }
            PointerKind::Release => {
                let block = match self.drag {
                    Some(Drag::Block { block, .. }) => Some(block.id),
                    _ => None,
                };
                let sound = matches!(self.drag, Some(Drag::Sound { .. }));
                self.finish_drag();
                let block = self.blocks().iter().find(|b| Some(b.id) == block);
                if block.is_some_and(|b| b.end() > self.document().last_frame()) {
                    self.status = "It goes on after the video ends".into();
                }
                if let Some(note) = self.cut_note().filter(|_| sound) {
                    self.status = note.into();
                }
            }
            // Over the names it goes through the rows.
            PointerKind::Scroll([_, y]) if event.at[0] < crate::timeline::NAMES => {
                let most = self.lanes().len().saturating_sub(crate::timeline::LANES);
                let by = if y < 0.0 { 1 } else { -1 };
                self.lane = self.lane.saturating_add_signed(by).min(most);
            }
            PointerKind::Scroll([x, y]) if x.abs() > y.abs() => self.slide(timeline.frames(x)),
            PointerKind::Scroll([_, y]) => {
                let at = timeline.frame_at(event.at[0]) as f32;
                let last = self.document().last_frame();
                self.look_at(self.span().zoom((-y * 0.002).exp(), at, last));
            }
            PointerKind::Hover => {}
        }
    }

    /// Go through the rows to that of what is selected, if it is out of view.
    pub(crate) fn show_lane(&mut self) {
        let lanes = self.lanes();
        self.lane = self.first_lane(lanes.len());
        if let Some(at) = lanes.iter().position(|lane| lane.selected) {
            let last = self.lane + crate::timeline::LANES - 1;
            self.lane = if at > last {
                self.lane + at - last
            } else {
                self.lane.min(at)
            };
        }
    }

    /// The first row that shows, out of `count`.
    pub(crate) fn first_lane(&self, count: usize) -> usize {
        self.lane.min(count.saturating_sub(crate::timeline::LANES))
    }

    /// Select the thing that a row is of, unless a part of it is selected already.
    fn select_whole(&mut self, pick: Pick) {
        let own = self.object().map(|o| self.document().whole(o.id()));
        let is_own = match pick {
            Pick::Object(id) => own == Some(id) && !self.is_several(),
            _ => self.selected == Some(pick),
        };
        if !is_own {
            self.select(Some(pick));
        }
    }

    /// Move what the timeline shows to the right.
    fn slide(&mut self, frames: f32) {
        let span = self.span();
        self.look_at(Span {
            from: span.from - frames,
            ..span
        });
    }
}

pub(crate) fn shape_name(shape: &Shape) -> &'static str {
    match shape {
        Shape::Cube => "Cube",
        Shape::Sphere => "Sphere",
        Shape::Cylinder => "Cylinder",
        Shape::Plane => "Plane",
        Shape::Bone => "Bone",
        Shape::Made(_) => "Shape",
    }
}

/// Up to three decimals, and no more than it needs.
pub(crate) fn number(value: f32) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

/// `#rrggbb`, with or without the `#`.
pub(crate) fn write_color(color: Color) -> String {
    let [r, g, b] = [color.r, color.g, color.b].map(|c| (c * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [1240.0, crate::timeline::HEIGHT];

    fn point(editor: &mut Editor, kind: PointerKind, x: f32, button: PointerButton) {
        editor.act(Act::Timeline(PointerEvent {
            kind,
            at: [x, 10.0],
            size: SIZE,
            button,
        }));
    }

    /// A minute long, with a tenth of it showing.
    fn zoomed() -> Editor {
        let mut editor = Editor::default();
        editor.project.edit(Edit::SetLastFrame(1800)).unwrap();
        editor.act(Act::Zoom(0.1));
        assert_eq!(editor.span().frames, 180.0);
        editor
    }

    #[test]
    fn the_wheel_zooms_the_timeline_and_the_pointer_slides_it() {
        let mut editor = zoomed();
        editor.act(Act::ShowAll);
        let x = 700.0;
        let line = |editor: &Editor| Timeline::new(1800, editor.span(), SIZE);
        let under = line(&editor).frame_at(x);
        point(
            &mut editor,
            PointerKind::Scroll([0.0, 900.0]),
            x,
            PointerButton::Left,
        );
        assert!(editor.span().frames < 400.0);
        assert_eq!(line(&editor).frame_at(x), under);
        assert_eq!(editor.frame, 0.0, "the playhead stays");

        let from = editor.span().from;
        point(
            &mut editor,
            PointerKind::Scroll([-100.0, 3.0]),
            x,
            PointerButton::Left,
        );
        assert!(editor.span().from > from, "the content went left");
        let right = PointerButton::Right;
        point(&mut editor, PointerKind::Press, x, right);
        point(&mut editor, PointerKind::Drag, x + 100.0, right);
        point(&mut editor, PointerKind::Release, x + 100.0, right);
        assert!((editor.span().from - from).abs() < 0.01, "and back");
        assert_eq!(editor.frame, 0.0);
        assert!(!editor.project.can_redo() && editor.span().frames < 400.0);
        point(
            &mut editor,
            PointerKind::Scroll([0.0, -9000.0]),
            x,
            PointerButton::Left,
        );
        assert_eq!(editor.span(), Span::all(1800));
    }

    #[test]
    fn a_key_can_be_dragged_past_the_edge_of_a_zoomed_timeline() {
        let mut editor = zoomed();
        editor.act(Act::KeyAll);
        let row = |editor: &mut Editor, kind, x| {
            editor.act(Act::Timeline(PointerEvent {
                kind,
                at: [x, 39.0],
                size: SIZE,
                button: PointerButton::Left,
            }));
        };
        row(&mut editor, PointerKind::Press, crate::timeline::NAMES);
        for x in [600.0, 1239.0, 1239.0] {
            row(&mut editor, PointerKind::Drag, x);
        }
        row(&mut editor, PointerKind::Release, 1239.0);
        let frame = editor.on_frame();
        assert!(frame > 185, "it went on while held outside: {frame}");
        let keys = editor.object().unwrap().position.keys();
        assert_eq!(keys.iter().map(|k| k.frame).collect::<Vec<_>>(), [frame]);
        assert_eq!(editor.span().to(), editor.frame);
        editor.act(Act::Undo);
        assert!(editor.object().unwrap().position.key(0).is_some());
    }

    #[test]
    fn a_zoomed_timeline_follows_the_playhead() {
        let mut editor = zoomed();
        // Past the right edge it goes on, and a click on a name doesn't move it.
        point(&mut editor, PointerKind::Press, 600.0, PointerButton::Left);
        point(&mut editor, PointerKind::Drag, 1239.0, PointerButton::Left);
        point(
            &mut editor,
            PointerKind::Release,
            1239.0,
            PointerButton::Left,
        );
        assert!(editor.frame > 180.0);
        assert_eq!(editor.span().to(), editor.frame);
        let span = editor.span();
        point(&mut editor, PointerKind::Press, 20.0, PointerButton::Left);
        point(&mut editor, PointerKind::Release, 20.0, PointerButton::Left);
        assert_eq!((editor.span(), editor.frame), (span, span.from.ceil()));
        editor.act(Act::Step(-3));
        assert_eq!(editor.span().from, editor.frame);
        editor.act(Act::Start);
        assert_eq!(editor.span().from, 0.0);

        editor.act(Act::Play);
        editor.advance(Duration::from_millis(6500));
        assert_eq!(editor.span().from, editor.frame, "a new page");
        editor.advance(Duration::from_millis(1000));
        assert!(editor.span().from < editor.frame);
        editor.advance(Duration::from_secs(53));
        assert!(editor.frame < 20.0 && editor.span().from <= editor.frame);
        editor.act(Act::Play);

        // The same seconds show at another frame rate, and never past the end.
        editor.act(Act::Submit(
            Field::Video(VideoNumber::FrameRate),
            "60".into(),
        ));
        assert_eq!(editor.span().frames, 360.0);
        editor.act(Act::Submit(Field::Video(VideoNumber::Length), "2".into()));
        assert_eq!(editor.span(), Span::all(120));
    }

    #[test]
    fn colours_and_numbers_read_back() {
        for text in COLORS {
            assert_eq!(write_color(read_color(text).unwrap()), text);
        }
        assert_eq!(read_color("#12345"), None);
        assert_eq!(read_color("#+12345"), None);
        assert_eq!(number(-0.0001), "0");
        assert_eq!(number(100.0), "100");
        assert_eq!(number(1.25), "1.25");
    }

    #[test]
    fn ssr_fog_terrain_toggles_persist_in_document_and_undo() {
        let mut editor = Editor::default();
        assert_eq!(editor.document().ssr_strength(), 0.0);
        assert!(editor.document().fog().is_none());
        assert!(editor.document().terrain().is_none());

        editor.act(Act::ToggleSsr);
        editor.act(Act::ToggleFog);
        editor.act(Act::ToggleTerrain);

        assert!(editor.document().ssr_strength() > 0.0);
        assert!(editor.document().fog().is_some());
        let terrain = editor
            .document()
            .terrain()
            .expect("terrain should be stored in document");
        assert!(
            terrain.height_at(0.0, 0.0).abs() < 0.05,
            "studio terrain must not bury origin objects"
        );

        // Export/play path calls `document.scene(..)` directly and must see all toggles.
        let exported = editor.document().scene(0.0, OrbitCamera::default());
        assert!(exported.ssr_strength > 0.0);
        assert!(exported.fog.is_some());
        assert!(exported.terrain.is_some());

        // Undo reverses terrain toggle cleanly.
        editor.act(Act::Undo);
        assert!(editor.document().terrain().is_none());
        assert!(editor.document().fog().is_some());

        // Post-processing Grade toggle also persists in Document, flows to export, and undoes.
        assert!(editor.document().post().is_neutral());
        editor.act(Act::CyclePost);
        assert_eq!(editor.post_preset_name(), "Cinema");
        assert_eq!(editor.document().post(), PostProcess::cinematic());
        assert_eq!(
            editor.document().scene(0.0, OrbitCamera::default()).post,
            PostProcess::cinematic()
        );
        editor.act(Act::Undo);
        assert!(editor.document().post().is_neutral());
    }

    #[test]
    fn material_and_lights_persist_in_document_export_dirty_and_undo() {
        let mut editor = Editor::default();
        assert!(!editor.is_changed());
        assert_eq!(editor.selected_material_preset(), MaterialPreset::None);
        assert_eq!(editor.lighting_rig_name(), "Sun");
        assert!(editor.document().lights().is_empty());

        // Cycling material persists in Document, marks dirty, and exports via Document::scene.
        editor.act(Act::CycleMaterial);
        assert!(editor.is_changed());
        assert_eq!(editor.selected_material_preset(), MaterialPreset::BrickWall);
        assert_eq!(
            editor.document().objects()[0].material,
            MaterialPreset::BrickWall
        );
        let exported = editor.document().scene(0.0, OrbitCamera::default());
        assert_eq!(exported.cubes[0].surface_paint.len(), Face::ALL.len());

        // Undo restores bare material cleanly and clears dirty state.
        editor.act(Act::Undo);
        assert!(!editor.is_changed());
        assert_eq!(editor.selected_material_preset(), MaterialPreset::None);
        assert_eq!(
            editor.document().objects()[0].material,
            MaterialPreset::None
        );
        let exported = editor.document().scene(0.0, OrbitCamera::default());
        assert!(exported.cubes[0].surface_paint.is_empty());

        // Cycling lights persists in Document, flows to export, and undoes cleanly.
        editor.act(Act::CycleLights);
        assert!(editor.is_changed());
        assert_eq!(editor.lighting_rig_name(), "3-Point");
        assert_eq!(editor.document().lights().len(), 3);
        let exported = editor.document().scene(0.0, OrbitCamera::default());
        assert_eq!(exported.lights, editor.document().lights());

        editor.act(Act::CycleLights);
        assert_eq!(editor.lighting_rig_name(), "Neon");
        editor.act(Act::CycleLights);
        assert_eq!(editor.lighting_rig_name(), "Torch");
        editor.act(Act::CycleLights);
        assert_eq!(editor.lighting_rig_name(), "Sun");
        assert!(editor.document().lights().is_empty());

        editor.act(Act::Undo);
        assert_eq!(editor.lighting_rig_name(), "Torch");
        assert_eq!(editor.document().lights().len(), 3);
    }

    #[test]
    fn object_id_reuse_after_undo_starts_with_bare_material() {
        let mut editor = Editor::default();

        // Add a second cube, assign a procedural material, then undo both steps so
        // the next added object reuses the exact same ObjectId.
        editor.act(Act::Add(Thing::Shape(Shape::Cube)));
        let second_id = editor.object().unwrap().id();
        editor.act(Act::CycleMaterial);
        assert_eq!(
            editor.document().object(second_id).unwrap().material,
            MaterialPreset::BrickWall
        );

        editor.act(Act::Undo);
        editor.act(Act::Undo);
        assert!(editor.document().object(second_id).is_none());

        editor.act(Act::Add(Thing::Shape(Shape::Cube)));
        let reused_id = editor.object().unwrap().id();
        assert_eq!(reused_id, second_id);
        assert_eq!(
            editor.document().object(reused_id).unwrap().material,
            MaterialPreset::None
        );
        assert_eq!(editor.selected_material_preset(), MaterialPreset::None);
        let scene = editor.scene();
        assert!(scene.cubes[1].surface_paint.is_empty());

        // Deleting an object with a material and adding another never leaks stale material.
        editor.act(Act::CycleMaterial);
        assert_eq!(editor.selected_material_preset(), MaterialPreset::BrickWall);
        editor.act(Act::Delete);
        editor.act(Act::Add(Thing::Shape(Shape::Cube)));
        assert_eq!(editor.selected_material_preset(), MaterialPreset::None);
        assert!(editor.scene().cubes[1].surface_paint.is_empty());
    }

    #[test]
    fn cycle_material_expands_folded_figure_and_disables_bones() {
        let mut editor = Editor::default();

        // Adding a multi-part figure selects its folded root.
        editor.act(Act::Add(Thing::Figure));
        let root_id = editor.object().unwrap().id();
        let figure_parts: Vec<ObjectId> = crate::moves::parts(editor.document(), root_id)
            .into_iter()
            .map(Object::id)
            .collect();
        assert!(figure_parts.len() > 1);
        assert!(editor.can_cycle_material());

        // Cycling material on the folded figure updates all non-bone parts in one step.
        editor.act(Act::CycleMaterial);
        for &part_id in &figure_parts {
            assert_eq!(
                editor.document().object(part_id).unwrap().material,
                MaterialPreset::BrickWall,
                "every part of folded figure should receive material preset"
            );
        }

        // Single undo clears all parts of the figure back to bare.
        editor.act(Act::Undo);
        for &part_id in &figure_parts {
            assert_eq!(
                editor.document().object(part_id).unwrap().material,
                MaterialPreset::None
            );
        }

        // Unfolding the figure scopes material cycling to the selected part only.
        editor.act(Act::Unfold(root_id));
        editor.act(Act::CycleMaterial);
        assert_eq!(
            editor.document().object(root_id).unwrap().material,
            MaterialPreset::BrickWall
        );
        for &part_id in &figure_parts[1..] {
            assert_eq!(
                editor.document().object(part_id).unwrap().material,
                MaterialPreset::None,
                "unfolded figure should only update selected part"
            );
        }

        // A bone hierarchy (as used by skinned models) disables cycling and ignores Act::CycleMaterial.
        let root_bone = Object::new(Shape::Bone, "Hips", Color::WHITE);
        let child_bone = Object::new(Shape::Bone, "Spine", Color::WHITE);
        let bone_id = editor
            .project
            .add_group(vec![(root_bone, None), (child_bone, Some(0))])
            .unwrap();
        editor.act(Act::Select(Pick::Object(bone_id)));
        assert!(!editor.can_cycle_material());
        assert_eq!(editor.selected_material_preset(), MaterialPreset::None);

        let before = editor.document().clone();
        editor.act(Act::CycleMaterial);
        assert_eq!(editor.document(), &before);
    }
}
