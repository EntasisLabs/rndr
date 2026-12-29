//! Where a HUD is made: the picture of a game with the HUD over it, whose parts are dragged
//! to where they go, and beside that what there is to add and to set.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use rndr_core::{Color, World};
use rndr_kit::{PointerEvent, PointerKind};
use rndr_motion::{Document, Edit, Play, Project, Scene3d};
use rndr_paint::{Affine, Canvas};
use serde_json::{Map, Value};

use crate::editor::{Act, Editor, Wanted};
use crate::file;
use crate::game::Game;
use crate::hud::design::{
    is_wrong, Dressed, Field, Followed, Kind, Pictured, Piece, Sum, Takes, Tried, Worth, ALL,
    BASES, READY, SHAPES, TINTS,
};
use crate::hud::{Hud, HudDesign, HudPart, HudSpot, Overlay, Painting, Picture};
use crate::starts::Start;

mod screen;
mod stage;

use stage::{Guide, Hold, Stage};

/// What the name of a file of a HUD ends with.
pub(crate) const HUD: &str = ".hud.json";
/// How many steps can be undone.
const STEPS: usize = 200;
/// How large a file with a picture can be.
const LARGEST: u64 = 16 << 20;

/// Whether `path` is the file of a HUD.
pub(crate) fn is_hud(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.to_lowercase().ends_with(HUD)
}

/// Something that is done while a HUD is made.
#[derive(Clone, Debug)]
pub struct HudAct(pub(crate) Does);

/// Where a setting of a part is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Where {
    /// In which one of a list, when it isn't about the part itself.
    pub item: Option<(&'static str, usize)>,
    pub key: &'static str,
}

/// What is shown on the left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Left {
    #[default]
    Add,
    Parts,
    Start,
}

/// What is shown on the right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Right {
    #[default]
    Look,
    Part,
    Values,
}

#[derive(Clone, Debug)]
pub(crate) enum Does {
    /// The pointer over the picture.
    Stage(PointerEvent),
    Left(Left),
    Right(Right),
    Pick(u32),
    Add(Kind),
    /// Have a setting be this, or go back to what it is by itself.
    Set(Where, Option<Value>),
    /// One more in a list, and one less.
    More(&'static str),
    Less(&'static str, usize),
    /// Earlier in a list.
    Before(&'static str, usize),
    /// When it shows.
    Show(String),
    Spot(HudSpot),
    InLine(bool),
    Scale(f32),
    Behind(bool),
    /// One of the five looks.
    Base(usize),
    Shape(usize),
    Font(String),
    SmallFont(String),
    Capitals(bool),
    Glow(f32),
    Sways(f32),
    /// Which colour, and which one of those it has.
    Tint(usize, usize, Color),
    /// What a value is while it is tried.
    Try(String, String),
    /// Of which shape the screen is that it is seen on.
    Screen(usize),
    /// Start again with one that is there.
    Ready(usize),
    Open,
    SaveAs,
    /// Choose a file for a picture.
    Picture(Where),
    /// Play the game with it.
    Play,
    Leave,
    Stay,
    Done,
    /// A slider was let go of.
    LetGo,
    /// The pointer went over something.
    Nothing,
}

/// Whose HUD it is.
#[derive(Clone, Debug)]
enum Home {
    /// Of the scene that is open.
    Scene,
    /// One in a file, or one that is going to be in one.
    File(Option<Followed>),
}

/// The HUD that is being made.
pub(crate) struct HudMaker {
    design: HudDesign,
    /// As it is in the scene or in the file.
    saved: HudDesign,
    undo: Vec<HudDesign>,
    redo: Vec<HudDesign>,
    /// The design before what is being done to it, and what that is.
    was: Option<(HudDesign, String)>,
    picked: Option<u32>,
    left: Left,
    right: Right,
    home: Home,
    /// What is behind it.
    scene: Document,
    play: Play,
    overlay: Overlay,
    /// Which one of [`stage::SCREENS`] it is seen on.
    screen: usize,
    hold: Option<Hold>,
    guides: Vec<Guide>,
    /// Where the pointer is.
    over: Option<[f32; 2]>,
    /// Where everything was painted, and how large that was.
    seen: Rc<RefCell<Stage>>,
    /// Pictures of what can be added, in the look that it has.
    cards: Rc<Cards>,
    /// Going back was asked for, which would lose something.
    leaving: bool,
}

/// What pictures of parts and of HUDs are painted from.
struct Cards {
    of: Dressed,
    parts: Vec<Option<HudPart>>,
    looks: Vec<HudPart>,
}

/// Those to start from, which look the same each time.
struct Starts(Vec<Painting>);

impl Cards {
    fn new(design: &HudDesign, game: &Play) -> Self {
        let alone = |look: Dressed, kind: Kind| {
            let (piece, tries) = HudDesign::new_piece(kind);
            let mut alone = HudDesign::default();
            (alone.look, alone.tries) = (look, tries);
            let id = alone.add(piece);
            let mut hud = Hud::default();
            hud.try_out(&alone, game, Tried::Edited(Some(id)));
            hud.take_part()
        };
        let parts = ALL.iter().map(|about| {
            // It is about all of the screen, or has nothing to show yet.
            about.spot?;
            alone(design.look.clone(), about.kind)
        });
        let looks = (0..BASES.len()).filter_map(|at| alone(Dressed::from_base(at), Kind::Hero));
        Self {
            of: design.look.clone(),
            parts: parts.collect(),
            looks: looks.collect(),
        }
    }
}

impl Starts {
    /// All of them, made once.
    fn all() -> Rc<Self> {
        thread_local! {
            static ALL: RefCell<Option<Rc<Starts>>> = const { RefCell::new(None) };
        }
        ALL.with_borrow_mut(|all| {
            let new = || {
                Rc::new(Self(
                    READY.iter().filter_map(|r| preview(&r.design())).collect(),
                ))
            };
            Rc::clone(all.get_or_insert_with(new))
        })
    }
}

/// Paints the picture of one of [`READY`], as large as fits.
fn small(at: usize) -> impl Fn(&World, &mut Canvas, [f32; 2]) {
    let starts = Starts::all();
    move |world, canvas, size| {
        if let Some(painting) = starts.0.get(at) {
            let all = stage::screen(0);
            let times = (size[0] / all[0]).min(size[1] / all[1]);
            canvas.push_transform(Affine::scale(times));
            painting.paint(world, canvas, all);
            canvas.pop_transform();
        }
    }
}

/// Paints one for where everything begins.
pub(crate) fn first_picture() -> impl Fn(&World, &mut Canvas, [f32; 2]) {
    small(0)
}

/// What a HUD looks like by itself.
fn preview(design: &HudDesign) -> Option<Painting> {
    let play = behind(&stand_in())?;
    let mut overlay = Overlay::default();
    // Until everything has come in.
    for _ in 0..12 {
        follow(&mut overlay, design, &play, Tried::Shown, 0.1);
    }
    Some(overlay.painting(&play).alone())
}

fn follow(overlay: &mut Overlay, design: &HudDesign, play: &Play, tried: Tried, passed: f32) {
    let mut hud = Hud::default();
    hud.try_out(design, play, tried);
    let actions = crate::input::Actions::default().guessing();
    let players = play.heroes().len();
    let keys = |name: &str, player: usize| actions.on_key(name, player, players, false);
    overlay.follow(hud, play, Duration::from_secs_f32(passed), &keys);
}

/// A scene for a HUD that isn't in one.
fn stand_in() -> Document {
    Start::Brawl.editor().document().clone()
}

/// The game in `scene`, when there is someone in it.
fn behind(scene: &Document) -> Option<Play> {
    let hero = scene.objects().iter().map(|object| object.id());
    let mut heroes = hero.filter(|id| scene.role(*id) == rndr_motion::Role::Hero);
    Play::new(scene, Some(heroes.next()?), 0.0)
}

impl HudMaker {
    fn new(design: HudDesign, home: Home, scene: &Document) -> Option<Self> {
        let own = behind(scene).map(|play| (scene.clone(), play));
        let (scene, play) = own.or_else(|| {
            let scene = stand_in();
            Some((scene.clone(), behind(&scene)?))
        })?;
        let mut maker = Self {
            cards: Rc::new(Cards::new(&design, &play)),
            left: if design.parts.is_empty() {
                Left::Start
            } else {
                Left::Add
            },
            saved: design.clone(),
            design,
            undo: Vec::new(),
            redo: Vec::new(),
            was: None,
            picked: None,
            right: Right::default(),
            home,
            scene,
            play,
            overlay: Overlay::default(),
            screen: 0,
            hold: None,
            guides: Vec::new(),
            over: None,
            seen: Rc::default(),
            leaving: false,
        };
        // It is there at once.
        maker.go_on(1.0);
        Some(maker)
    }

    pub fn is_changed(&self) -> bool {
        self.design != self.saved
    }

    /// The file it is in, if there is one.
    pub fn path(&self) -> Option<&Path> {
        match &self.home {
            Home::File(Some(file)) => Some(file.path()),
            _ => None,
        }
    }

    /// Whether it isn't in a scene.
    pub fn is_alone(&self) -> bool {
        matches!(self.home, Home::File(_))
    }

    /// The picture behind it. The stage has the height that a window has, and there can be
    /// more above and below.
    pub fn scene(&self) -> Scene3d {
        let mut scene = self.play.scene();
        let more = self.seen.borrow().more();
        let camera = &mut scene.camera;
        let aspect = stage::SCREENS[self.screen].1;
        let mut half = (camera.fov_y * 0.5).tan();
        if camera.fit > aspect {
            half *= camera.fit / aspect;
        }
        camera.fit = 0.0;
        camera.fov_y = 2.0 * (half * more).atan();
        scene
    }

    fn go_on(&mut self, passed: f32) {
        let tried = Tried::Edited(self.picked);
        follow(&mut self.overlay, &self.design, &self.play, tried, passed);
    }

    /// What is done from here on is one step to undo, as long as it is about the same.
    fn begin(&mut self, what: impl Into<String>) {
        let what = what.into();
        if self.was.as_ref().is_some_and(|(_, was)| *was != what) {
            self.commit();
        }
        if self.was.is_none() {
            self.was = Some((self.design.clone(), what));
        }
    }

    fn commit(&mut self) {
        if let Some((was, _)) = self.was.take().filter(|(was, _)| *was != self.design) {
            self.undo.push(was);
            let more = self.undo.len().saturating_sub(STEPS);
            self.undo.drain(..more);
            self.redo.clear();
        }
    }

    /// Do it as one step.
    fn change(&mut self, change: impl FnOnce(&mut HudDesign)) {
        self.commit();
        self.begin("");
        change(&mut self.design);
        self.commit();
        self.keep_real();
    }

    fn keep_real(&mut self) {
        self.picked = self.picked.filter(|id| self.design.piece(*id).is_some());
        if self.picked.is_none() && self.right == Right::Part {
            self.right = Right::Look;
        }
        if self.cards.of != self.design.look {
            self.cards = Rc::new(Cards::new(&self.design, &self.play));
        }
    }

    fn step_back(&mut self) {
        self.hold = None;
        self.guides.clear();
        self.commit();
        if let Some(was) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.design, was));
            self.keep_real();
        }
    }

    fn step_forward(&mut self) {
        self.commit();
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.design, next));
            self.keep_real();
        }
    }

    fn piece(&self) -> Option<&Piece> {
        self.design.piece(self.picked?)
    }

    fn piece_mut(&mut self) -> Option<&mut Piece> {
        let id = self.picked?;
        self.design.parts.iter_mut().find(|piece| piece.id == id)
    }

    fn pick(&mut self, id: Option<u32>) {
        self.commit();
        self.picked = id;
        self.right = match (id, self.right) {
            (Some(_), _) => Right::Part,
            (None, Right::Part) => Right::Look,
            (None, right) => right,
        };
    }

    /// Something about the part that is picked, which goes on until something else is done.
    fn set(&mut self, what: impl Into<String>, set: impl FnOnce(&mut Piece)) {
        let what = format!("{:?} {}", self.picked, what.into());
        self.begin(what);
        if let Some(piece) = self.piece_mut() {
            set(piece);
        }
    }

    fn add(&mut self, kind: Kind) {
        let (piece, tries) = HudDesign::new_piece(kind);
        let mut id = 0;
        self.change(|design| {
            id = design.add(piece);
            for (name, value) in tries {
                if !design.tries.iter().any(|(given, _)| *given == name) {
                    design.tries.push((name, value));
                }
            }
        });
        self.pick(Some(id));
    }

    fn duplicate(&mut self) {
        let Some(mut piece) = self.piece().cloned() else {
            return;
        };
        if let Some(off) = &mut piece.off {
            *off = off.map(|way| way + 16.0);
        }
        let mut id = 0;
        self.change(|design| id = design.add(piece));
        self.pick(Some(id));
    }

    fn delete(&mut self) {
        if let Some(id) = self.picked {
            self.hold = None;
            self.change(|design| design.parts.retain(|piece| piece.id != id));
        }
    }

    fn escape(&mut self) {
        if self.hold.take().is_some() {
            self.guides.clear();
            if let Some((was, _)) = self.was.take() {
                self.design = was;
            }
        } else {
            self.pick(None);
        }
    }

    /// Have another design in the place of this one.
    fn replace(&mut self, new: HudDesign) {
        self.change(|design| *design = new);
        self.pick(None);
        self.left = Left::Add;
        self.right = Right::Look;
    }

    /// Set a value of the part that is picked.
    fn set_value(&mut self, at: Where, value: Option<Value>) {
        // Words go on for as long as they are typed.
        self.set(format!("{at:?}"), |piece| {
            let Some(set) = settings(piece, at.item) else {
                return;
            };
            match value {
                Some(value) => set.insert(at.key.to_owned(), value),
                None => set.remove(at.key),
            };
        });
    }

    fn list(&mut self, key: &str, change: impl FnOnce(&mut Vec<Value>)) {
        let Some(id) = self.picked else {
            return;
        };
        self.change(|design| {
            let piece = design.parts.iter_mut().find(|piece| piece.id == id);
            let list = piece.map(|piece| {
                piece
                    .set
                    .entry(key)
                    .or_insert_with(|| Value::Array(Vec::new()))
            });
            if let Some(Value::Array(all)) = list {
                change(all);
            }
        });
    }

    /// Put a picture into the design, and show it at `at`.
    fn use_picture(&mut self, at: Where, path: &Path) -> Result<(), String> {
        let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        if size > LARGEST {
            return Err("it is larger than 16 MB".into());
        }
        let picture = Picture::new(std::fs::read(path).map_err(|e| e.to_string())?);
        let Some([wide, high]) = picture.size() else {
            return Err("it isn't a PNG, JPEG or WebP picture".into());
        };
        let there = self.design.pictures.iter();
        let mut there = there.filter(|other| other.picture == picture);
        let name = match there.next() {
            Some(other) => other.name.clone(),
            None => {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                let is_free = |name: &String| self.design.pictured(name).is_none();
                let more = (2..).map(|n| format!("{stem} {n}"));
                let mut names = std::iter::once(stem.to_string()).chain(more);
                names.find(is_free).unwrap_or_default()
            }
        };
        let file = path.file_name().map(|name| name.to_string_lossy().into());
        let Some(id) = self.picked else {
            return Ok(());
        };
        self.change(|design| {
            if design.pictured(&name).is_none() {
                design.pictures.push(Pictured {
                    name: name.clone(),
                    picture,
                    file,
                });
            }
            let piece = design.parts.iter_mut().find(|piece| piece.id == id);
            let Some(piece) = piece else {
                return;
            };
            if piece.kind == Kind::Picture {
                // As it is, but not larger than what it is over.
                let fits = (400.0 / wide as f32).min(400.0 / high as f32).min(1.0);
                for (key, side) in [("wide", wide), ("high", high)] {
                    let side = (side as f32 * fits).round().max(8.0);
                    piece.set.insert(key.into(), (side as i64).into());
                }
            }
            if let Some(set) = settings(piece, at.item) {
                set.insert(at.key.into(), name.into());
            }
        });
        Ok(())
    }

    /// Every value that something shows, each once, with what it is tried with.
    fn values(&self) -> Vec<(String, Option<Worth>)> {
        let mut values: Vec<(String, Option<Worth>)> = Vec::new();
        for name in self.design.names() {
            if values.iter().any(|(there, _)| *there == name) {
                continue;
            }
            let mut tries = self.design.tries.iter();
            let tried = tries.find(|(given, _)| *given == name);
            values.push((name, tried.map(|(_, value)| value.clone())));
        }
        values
    }

    /// What is wrong with a part, so that a file of it couldn't be read.
    fn is_wrong(piece: &Piece) -> bool {
        fn any(set: &Map<String, Value>, fields: &[Field]) -> bool {
            fields
                .iter()
                .any(|field| match (field.takes, set.get(field.key)) {
                    (_, None) => false,
                    (Takes::List(_, fields), Some(Value::Array(all))) => {
                        let mut all = all.iter().filter_map(Value::as_object);
                        all.any(|set| any(set, fields))
                    }
                    (_, Some(value)) => is_wrong(field, value).is_some(),
                })
        }
        wrong_show(&piece.show).is_some() || any(&piece.set, piece.kind.about().fields)
    }

    /// Why it can't be kept as it is.
    fn trouble(&self) -> Option<String> {
        let wrong = self.design.parts.iter().find(|piece| Self::is_wrong(piece));
        wrong.map(|piece| format!("Something in {} isn't right yet", piece.kind.about().name))
    }

    fn does(&mut self, does: Does, held: bool) {
        match does {
            Does::Stage(event) => self.point(event, held),
            Does::Left(left) => self.left = left,
            Does::Right(right) => self.right = right,
            Does::Pick(id) => self.pick(Some(id)),
            Does::Add(kind) => self.add(kind),
            Does::Set(at, value) => self.set_value(at, value),
            Does::More(key) => self.list(key, |all| {
                // Like the last one, which is nearly always what comes next.
                let new = all.last().cloned();
                all.push(new.unwrap_or_else(|| Value::Object(Map::new())));
            }),
            Does::Less(key, at) => self.list(key, |all| {
                if at < all.len() {
                    all.remove(at);
                }
            }),
            Does::Before(key, at) => self.list(key, |all| {
                if (1..all.len()).contains(&at) {
                    all.swap(at - 1, at);
                }
            }),
            Does::Show(show) => self.set("show", |piece| piece.show = show),
            Does::Spot(spot) => {
                self.set("spot", |piece| (piece.spot, piece.off) = (spot, None));
                self.commit();
            }
            Does::InLine(in_line) => {
                self.set("in line", |piece| {
                    piece.off = (!in_line).then_some(piece.off.unwrap_or([0.0; 2]));
                });
                self.commit();
            }
            Does::Scale(scale) => self.set("scale", |piece| piece.scale = scale),
            Does::Behind(behind) => {
                self.set("behind", |piece| piece.behind = behind);
                self.commit();
            }
            Does::Base(at) => self.change(|design| design.look = Dressed::from_base(at)),
            Does::Shape(at) => self.change(|design| design.look.look.shape = SHAPES[at].1),
            Does::Font(font) => self.change(|design| design.look.look.font = font),
            Does::SmallFont(font) => self.change(|design| design.look.look.small_font = font),
            Does::Capitals(on) => self.change(|design| design.look.look.capitals = on),
            Does::Glow(glow) => {
                self.begin("glow");
                self.design.look.look.glow = glow;
            }
            Does::Sways(sways) => {
                self.begin("sways");
                self.design.look.look.sways = sways;
            }
            Does::Tint(tint, at, color) => {
                self.begin(format!("tint {tint} {at}"));
                if let Some(own) = (TINTS[tint].of)(&mut self.design.look.look).get_mut(at) {
                    *own = Color { a: own.a, ..color };
                }
            }
            Does::Try(name, words) => {
                self.begin(format!("try {name}"));
                let value = match words.trim().parse::<f32>() {
                    Ok(number) if number.is_finite() => Worth::Number(number),
                    _ => Worth::Words(words),
                };
                let tries = &mut self.design.tries;
                match tries.iter_mut().find(|(given, _)| *given == name) {
                    Some((_, given)) => *given = value,
                    None => tries.push((name, value)),
                }
            }
            Does::Screen(at) => self.screen = at,
            Does::Ready(at) => {
                if let Some(ready) = READY.get(at) {
                    self.replace(ready.design());
                }
            }
            Does::LetGo => {
                self.commit();
                self.keep_real();
            }
            // Those are up to the editor.
            Does::Open
            | Does::SaveAs
            | Does::Picture(_)
            | Does::Play
            | Does::Leave
            | Does::Stay
            | Does::Done
            | Does::Nothing => {}
        }
        self.keep_real();
    }
}

/// What is wrong with when something shows.
fn wrong_show(show: &str) -> Option<String> {
    (!show.trim().is_empty())
        .then(|| Sum::read(show).err())
        .flatten()
}

/// The settings of a part, or of one of those in a list of it.
fn settings<'a>(
    piece: &'a mut Piece,
    item: Option<(&str, usize)>,
) -> Option<&'a mut Map<String, Value>> {
    match item {
        None => Some(&mut piece.set),
        Some((list, at)) => piece.set.get_mut(list)?.get_mut(at)?.as_object_mut(),
    }
}

impl Editor {
    /// Make the HUD of this scene.
    pub(crate) fn make_hud(&mut self) {
        self.pause();
        let design = match self.document().hud() {
            None => HudDesign::default(),
            Some(text) => match HudDesign::from_json(text) {
                Ok(design) => design,
                Err(trouble) => {
                    self.status = format!("Can't read the HUD of this scene: {trouble}");
                    return;
                }
            },
        };
        self.start_huds(design, Home::Scene);
    }

    fn start_huds(&mut self, design: HudDesign, home: Home) {
        let maker = HudMaker::new(design, home, self.document());
        self.huds = maker.map(Box::new);
        self.status.clear();
        self.show();
    }

    /// Work on the HUD in the file at `path`. When nothing is there yet, saving makes it.
    pub(crate) fn open_hud(&mut self, path: &Path) -> Result<(), String> {
        let design = if path.exists() {
            HudDesign::open(path).map_err(|e| e.to_string())?
        } else {
            HudDesign::default()
        };
        self.pause();
        self.start_huds(design, Home::File(Some(Followed::new(path))));
        Ok(())
    }

    pub(crate) fn has_changed_hud(&self) -> bool {
        self.huds.as_ref().is_some_and(|maker| maker.is_changed())
    }

    /// Make one that isn't in a file yet.
    pub(crate) fn start_hud(&mut self) {
        self.start_huds(HudDesign::default(), Home::File(None));
    }

    /// Go on with the HUD that is made, for `passed` seconds.
    pub(crate) fn follow_hud(&mut self, passed: f32) {
        // While it is played, the game is what goes on.
        if self.is_in_play_mode() {
            return;
        }
        let Some(maker) = &mut self.huds else {
            return;
        };
        maker.go_on(passed);
        let Home::File(Some(file)) = &mut maker.home else {
            return self.show();
        };
        if file.is_new() {
            let (path, changed) = (file.path().to_owned(), maker.is_changed());
            match HudDesign::open(&path) {
                Ok(design) if design == maker.saved => {}
                // Someone else works on it too, such as an agent.
                Ok(design) if !changed => {
                    maker.saved = design.clone();
                    let picked = maker.picked;
                    maker.change(|own| *own = design);
                    maker.picked = picked;
                    maker.keep_real();
                    self.status = "Someone changed the file, and this is it now".into();
                }
                Ok(_) => {
                    self.status =
                        "Someone changed the file. Save to have yours, or open it again".into();
                }
                Err(trouble) => {
                    let trouble = trouble.to_string();
                    let line = trouble.lines().next().unwrap_or_default();
                    self.status = format!("Someone changed the file, but {line}");
                }
            }
        }
        self.show();
    }

    /// Do something while a HUD is made.
    pub(crate) fn hud_act(&mut self, act: Act) {
        let held = self.level.held;
        let Some(maker) = &mut self.huds else {
            return;
        };
        let is_over = match &act {
            Act::Huds(HudAct(Does::Stage(event))) => event.kind == PointerKind::Hover,
            Act::Huds(HudAct(does)) => matches!(does, Does::Nothing),
            _ => false,
        };
        if !is_over {
            self.status.clear();
        }
        let asked = maker.leaving && !is_over;
        maker.leaving &= is_over;
        match act {
            Act::Undo => maker.step_back(),
            Act::Redo => maker.step_forward(),
            Act::Cancel if asked => {}
            Act::Cancel => maker.escape(),
            Act::Delete => maker.delete(),
            Act::Duplicate => maker.duplicate(),
            Act::LetGo => maker.does(Does::LetGo, false),
            Act::Save => self.save_hud(),
            Act::Open => self.choose(Wanted::Hud),
            Act::Huds(HudAct(does)) => match does {
                Does::Open => self.choose(Wanted::Hud),
                Does::SaveAs => {
                    if self.is_hud_right() {
                        self.choose(Wanted::HudPlace);
                    }
                }
                Does::Picture(at) => {
                    maker.commit();
                    self.hud_picture = Some(at);
                    self.choose(Wanted::HudPicture);
                }
                Does::Play => self.play_hud(),
                Does::Leave => {
                    maker.commit();
                    if maker.is_changed() && !asked {
                        maker.leaving = true;
                    } else {
                        self.close_huds();
                    }
                }
                Does::Stay => {}
                Does::Done => self.finish_hud(),
                does => maker.does(does, held.ctrl || held.super_key),
            },
            _ => {}
        }
        self.show();
    }

    fn close_huds(&mut self) {
        self.huds = None;
        self.returned = true;
        // There was no scene, only this.
        self.starting |= self.document().objects().is_empty();
    }

    /// Whether the HUD can be kept. The status line says why not.
    fn is_hud_right(&mut self) -> bool {
        let Some(maker) = &mut self.huds else {
            return false;
        };
        maker.commit();
        let trouble = maker.trouble();
        self.status = trouble.clone().unwrap_or_default();
        trouble.is_none()
    }

    /// Put the HUD into the scene. Whether it is there.
    fn put_hud_in_scene(&mut self) -> bool {
        let Some(maker) = &self.huds else {
            return false;
        };
        if !maker.is_changed() {
            return true;
        }
        let design = maker.design.clone();
        let text = (!design.parts.is_empty()).then(|| design.to_json().into());
        if let Err(error) = self.project.edit(Edit::SetHud(text)) {
            self.status = error.to_string();
            return false;
        }
        if let Some(maker) = &mut self.huds {
            maker.saved = design;
        }
        true
    }

    fn finish_hud(&mut self) {
        if !self.is_hud_right() {
            return;
        }
        match self.huds.as_ref().map(|maker| &maker.home) {
            Some(Home::Scene) => {
                if self.put_hud_in_scene() {
                    self.close_huds();
                }
            }
            Some(Home::File(Some(_))) => {
                self.save_hud();
                if self.huds.as_ref().is_some_and(|maker| !maker.is_changed()) {
                    self.close_huds();
                }
            }
            _ => self.choose(Wanted::HudPlace),
        }
    }

    /// Save the scene with it, or the file it is in.
    fn save_hud(&mut self) {
        if !self.is_hud_right() {
            return;
        }
        let home = self.huds.as_ref().map(|maker| maker.home.clone());
        match home {
            Some(Home::Scene) => {
                if self.put_hud_in_scene() {
                    self.save();
                }
            }
            Some(Home::File(Some(file))) => self.save_hud_to(file.path().to_owned()),
            Some(Home::File(None)) => self.choose(Wanted::HudPlace),
            None => {}
        }
    }

    /// Write it to a file that was chosen. When it is that of a scene, it stays that.
    pub(crate) fn save_hud_as(&mut self, path: &Path) {
        let mut path = path.to_owned();
        if !is_hud(&path) {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            path.set_file_name(format!("{name}{HUD}"));
            // Nobody was asked about this one.
            if path.exists() {
                self.status = format!("Can't save: there is a {} already", path.display());
                return;
            }
        }
        self.save_hud_to(path);
    }

    fn save_hud_to(&mut self, path: PathBuf) {
        let Some(maker) = &mut self.huds else {
            return;
        };
        match file::write_text(&path, &maker.design.text_for(&path)) {
            Ok(()) => {
                self.status = format!("Saved {}", path.display());
                if let Home::File(file) = &mut maker.home {
                    *file = Some(Followed::new(path));
                    maker.saved = maker.design.clone();
                }
            }
            Err(error) => self.status = format!("Can't save: {error}"),
        }
    }

    /// Take the HUD in a file that was chosen or dropped.
    pub(crate) fn take_hud(&mut self, path: &Path) {
        // Over a scene that is open, it is meant for that.
        if self.huds.is_none() && !self.starting && !self.document().objects().is_empty() {
            self.make_hud();
        }
        let in_scene = self.huds.as_ref().is_some_and(|maker| !maker.is_alone());
        let done = if in_scene {
            // It becomes that of the scene.
            HudDesign::open(path)
                .map_err(|e| e.to_string())
                .map(|design| {
                    if let Some(maker) = &mut self.huds {
                        maker.replace(design);
                    }
                })
        } else if self.huds.as_ref().is_some_and(|maker| maker.is_changed()) {
            Err("save this one first".into())
        } else {
            self.open_hud(path)
        };
        if let Err(trouble) = done {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let line = trouble.lines().next().unwrap_or_default();
            self.status = format!("Can't open {name}: {line}");
        }
        self.show();
    }

    /// Take the picture in a file that was chosen or dropped.
    pub(crate) fn take_hud_picture(&mut self, path: &Path) {
        let whole = |key| Where { item: None, key };
        let asked = self.hud_picture.take();
        let Some(maker) = &mut self.huds else {
            return;
        };
        let at = asked.unwrap_or_else(|| {
            // It was dropped, so it is a part of its own, or is for the one that is picked.
            let kind = maker.piece().map(|piece| piece.kind.about());
            if kind.is_none_or(|about| about.field("picture").is_none()) {
                maker.add(Kind::Picture);
            }
            whole("picture")
        });
        if let Err(error) = maker.use_picture(at, path) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            self.status = format!("Can't use {name}: {error}");
        }
        self.show();
    }

    /// Play the game that is behind it.
    fn play_hud(&mut self) {
        if !self.is_hud_right() {
            return;
        }
        let Some(maker) = &self.huds else {
            return;
        };
        let mut project = Project::new(maker.scene.clone());
        let hud = Edit::SetHud(Some(maker.design.to_json().into()));
        let game = match project.edit(hud) {
            Ok(()) => Game::new(project.document(), Some(maker.play.player()), 0.0),
            Err(_) => None,
        };
        self.game = game.map(Game::trying);
    }
}
