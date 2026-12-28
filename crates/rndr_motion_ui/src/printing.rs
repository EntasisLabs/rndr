//! Something for a 3D printer: its bed, holes, what is wrong with it, and its file.

use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;

use rndr_core::{Color, FileDialog, FileFilter};
use rndr_kit::{view, View};
use rndr_motion::glam::Vec3;
use rndr_motion::{
    Corner, Cube, Document, Edit, Face, FaceCanvas, Fix, Form, Make, Object, ObjectId, OrbitCamera,
    Printer, Property, Scene3d, Shape, Sketch, Track, Trouble, Workshop,
};
use rndr_paint::{Canvas, Stroke};

use crate::editor::{shape_name, Act, Channel, Editor, Field, Mode, Pick, Work};
use crate::level::PRINT_STEPS;
use crate::maker::Stencil;
use crate::pieces::read_color;
use crate::screen::{AXES, HINTS};
use crate::shelf::Section;
use crate::{style, timeline};

/// Millimetres in one unit of a scene.
const MM: f32 = Printer::UNIT;
/// How large a plain shape is at first, in millimetres.
const FIRST: f32 = 20.0;
/// What a printer's axes are called, with ours. What goes up is Z there.
const AXES_UP: [(&str, usize); 3] = [("X", 0), ("Y", 2), ("Z", 1)];
/// How much one cubic centimetre of what most things are printed with weighs, in grams.
const PLA: f32 = 1.24;
/// Printers that many people have.
const PRINTERS: [(&str, [f32; 3]); 4] = [
    ("Bambu A1, P1, X1", [256.0; 3]),
    ("Bambu A1 mini", [180.0; 3]),
    ("Prusa MK4", [250.0, 210.0, 220.0]),
    ("Ender 3", [220.0, 220.0, 250.0]),
];
const SIDES: [&str; 3] = ["Wide", "Deep", "High"];
/// Keys that do nothing here.
const NOT_HERE: [&str; 2] = ["K", "Space"];
const BED: Color = Color::rgb(0.2, 0.21, 0.25); // design-lint: The colour of a thing in the scene.

/// A kind of file for the program of a printer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintFile {
    /// With the size and the colours.
    ThreeMf,
    /// Only the shape.
    Stl,
}

impl PrintFile {
    fn ending(self) -> &'static str {
        match self {
            Self::ThreeMf => "3mf",
            Self::Stl => "stl",
        }
    }
}

/// Something that can be printed as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ready {
    /// A tag with a hole for the ring, and a heart on it.
    Tag,
    /// To put pens in.
    Cup,
    /// Without a lid.
    Tray,
    /// For a phone to lean on.
    Stand,
}

/// `object` standing on its underside, which stays where it is when it grows.
pub(crate) fn standing(object: Object) -> Object {
    if object.joint != Vec3::ZERO || object.rotation.at(0.0) != Vec3::ZERO {
        return object;
    }
    let half = Vec3::Y * object.scale.at(0.0).y * 0.5;
    let at = object.position.at(0.0) - half;
    let mut object = object.at(at);
    object.joint = Vec3::NEG_Y * 0.5;
    object
}

/// A plain shape as large as it is at first.
pub(crate) fn first(mut object: Object) -> Object {
    object.scale = Track::new(Vec3::splat(FIRST / MM));
    let half = Vec3::Y * FIRST / MM * 0.5;
    standing(object.at(half))
}

/// This large, with the middle of its underside at `at`, all in millimetres.
fn solid(shape: Shape, name: &str, color: &str, size: [f32; 3], at: [f32; 3]) -> Object {
    let color = read_color(color).unwrap_or(Color::WHITE);
    let mut object = Object::new(shape, name, color).at(Vec3::from(at) / MM);
    object.scale = Track::new(Vec3::from(size) / MM);
    object.joint = Vec3::NEG_Y * 0.5;
    object
}

/// A hole through what goes from `on[0]` to `on[1]`, in the middle or at `at`. A round one
/// is a dent at the top.
pub(crate) fn hole(shape: &Shape, on: Option<[Vec3; 2]>, at: Option<Vec3>) -> Object {
    let mut object = Object::new(shape.clone(), shape_name(shape), Color::WHITE);
    let [low, high] = on.unwrap_or([Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 1.0, 1.0)]);
    let (size, middle) = (high - low, (low + high) * 0.5);
    // Whole millimetres.
    let wide = (size.x.min(size.z) * 0.4 * MM).round().clamp(2.0, 20.0) / MM;
    let place = at.unwrap_or(middle);
    let (size, bottom) = match shape {
        Shape::Sphere => (Vec3::splat(wide * 1.5), high.y - wide * 0.75),
        // A little longer, so that nothing thin is left at its ends.
        _ => (Vec3::new(wide, size.y + 0.2, wide), low.y - 0.1),
    };
    object.hole = true;
    object.scale = Track::new(size);
    object.joint = Vec3::NEG_Y * 0.5;
    object.at(place.with_y(bottom))
}

/// The cubes of `document`, with the holes cut into what is solid. Holes are only there
/// themselves when there is nothing else.
pub(crate) fn cut(document: &Document, camera: OrbitCamera) -> Vec<Cube> {
    let mut scene = document.scene(0.0, camera);
    let is_hole = |object: &Object| object.hole;
    if !document.objects().iter().any(is_hole) {
        return scene.cubes;
    }
    Workshop::default().show(&mut scene, document, 0.0, true);
    let only_holes = document.objects().iter().all(is_hole);
    let all = scene.cubes.into_iter().zip(document.objects());
    all.filter(|(_, object)| only_holes || !object.hole)
        .map(|(cube, _)| cube)
        .collect()
}

impl Ready {
    /// Every one.
    pub const ALL: [Self; 4] = [Self::Tag, Self::Cup, Self::Tray, Self::Stand];

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Tag => "Key tag",
            Self::Cup => "Cup",
            Self::Tray => "Tray",
            Self::Stand => "Stand",
        }
    }

    /// The objects it is made of, each with which of them it is attached to.
    pub(crate) fn objects(self) -> Vec<(Object, Option<usize>)> {
        let hole = |mut object: Object| {
            object.hole = true;
            (object, Some(0))
        };
        match self {
            Self::Tag => {
                let plate = [[-2.5, -1.0], [2.5, -1.0], [2.5, 1.0], [-2.5, 1.0]];
                let plate = plate.map(|at| Corner { at, round: 0.6 }).to_vec();
                vec![
                    (made("Key tag", "#4a86e8", plate, 0.3, Make::Lying), None),
                    (
                        {
                            let color = "#f4f1e8";
                            let heart = Stencil::Heart.larger(1.3);
                            let heart = made("Heart", color, heart, 0.15, Make::Lying);
                            heart.at(Vec3::new(0.6, 0.3, 0.0))
                        },
                        Some(0),
                    ),
                    hole(solid(
                        Shape::Cylinder,
                        "Ring hole",
                        "#ffffff",
                        [5.0, 5.0, 5.0],
                        [-19.0, -1.0, 0.0],
                    )),
                ]
            }
            Self::Cup => {
                let size = [70.0, 95.0, 70.0];
                let cup = solid(Shape::Cylinder, "Cup", "#4fb39a", size, [0.0; 3]);
                let (inside, at) = ([64.0, 95.0, 64.0], [0.0, 3.0, 0.0]);
                let inside = solid(Shape::Cylinder, "Inside", "#ffffff", inside, at);
                vec![(cup, None), hole(inside)]
            }
            Self::Tray => {
                let tray = solid(Shape::Cube, "Tray", "#d9a441", [90.0, 25.0, 60.0], [0.0; 3]);
                let (inside, at) = ([85.0, 25.0, 55.0], [0.0, 2.5, 0.0]);
                let inside = solid(Shape::Cube, "Inside", "#ffffff", inside, at);
                vec![(tray, None), hole(inside)]
            }
            Self::Stand => {
                // From the side, with what the phone stands in on the left.
                let side = [
                    [0.0, 0.0],
                    [8.0, 0.0],
                    [8.0, 0.4],
                    [2.7, 0.4],
                    [5.4, 7.8],
                    [4.8, 8.0],
                    [2.0, 0.4],
                    [0.4, 0.4],
                    [0.4, 1.4],
                    [0.0, 1.4],
                ];
                let side = side.map(Corner::sharp).to_vec();
                let mut stand = made("Stand", "#b06fc4", side, 7.0, Make::Standing);
                stand.rotation = Track::new(Vec3::Y * 90.0);
                vec![(stand, None)]
            }
        }
    }
}

/// Standing where the axes meet. Its outline is in units of the scene.
fn made(name: &str, color: &str, outline: Vec<Corner>, thick: f32, make: Make) -> Object {
    let sketch = Sketch {
        outline,
        holes: Vec::new(),
        make,
        thick,
        soft: 0.0,
    };
    let color = read_color(color).unwrap_or(Color::WHITE);
    let shape = Form::new(sketch).map_or(Shape::Cube, |form| Shape::Made(Arc::new(form)));
    standing(Object::new(shape, name, color))
}

/// What the editor knows about what is printed.
#[derive(Default)]
pub(crate) struct Print {
    shop: RefCell<Workshop>,
    pub hides_holes: bool,
    /// What is wrong with it, how large it is, and how much of it there is in cubic
    /// centimetres.
    fixes: Vec<Fix>,
    size: [f32; 3],
    volume: f32,
    /// What that was found out about.
    checked: Option<Document>,
    /// The lines on the bed, for a printer that is this large.
    lines: RefCell<Option<(Printer, FaceCanvas)>>,
}

/// Whether there is a use for `act` with something to print or to model. There is no
/// game, and nothing moves.
pub(crate) fn is_for_still(act: &Act) -> bool {
    !matches!(
        act,
        Act::Play
            | Act::PlayMode
            | Act::PlayAgain
            | Act::Work(Work::Animate)
            | Act::Mode(Mode::Pose | Mode::Draw | Mode::Erase)
            | Act::KeyAll
            | Act::Step(_)
            | Act::Export
            | Act::ExportGame
            | Act::Import
            | Act::PlaceCamera
            | Act::Select(Pick::Light | Pick::Video | Pick::Camera | Pick::Sounds)
    )
}

/// Lines a centimetre apart, with every fifth one stronger, from the middle.
fn lines(printer: Printer) -> FaceCanvas {
    let [wide, deep] = [printer.wide, printer.deep].map(|side| side * 2.0);
    let mut canvas = Canvas::new();
    let ink = |a| Color { a, ..Color::WHITE };
    let (across, along) = ((printer.wide * 0.05) as i32, (printer.deep * 0.05) as i32);
    let mut line = |from, to, at: i32| {
        let (a, width) = match at {
            0 => (0.4, 1.2),
            _ if at % 5 == 0 => (0.24, 1.0),
            _ => (0.1, 0.8),
        };
        canvas.stroke(
            rndr_paint::Path::line(from, to),
            ink(a),
            Stroke::solid(width),
        );
    };
    for at in -across..=across {
        let x = wide * 0.5 + at as f32 * 20.0;
        line([x, 0.0], [x, deep], at);
    }
    for at in -along..=along {
        let y = deep * 0.5 + at as f32 * 20.0;
        line([0.0, y], [wide, y], at);
    }
    FaceCanvas {
        scale: 3.0,
        ..FaceCanvas::new(canvas.into_scene(), wide, deep)
    }
}

/// What to say about a trouble, and what the button does that puts an end to it.
fn said(trouble: Trouble) -> (&'static str, &'static str) {
    match trouble {
        Trouble::Empty => ("Add a shape to print", ""),
        Trouble::Unprintable => ("Can't be printed", ""),
        Trouble::Gone => ("Holes take all of it away", ""),
        Trouble::Large => ("Larger than the printer", "Make it fit"),
        Trouble::Crowded => ("Too much for one print", ""),
        Trouble::OffBed => ("Beside the bed", "Move onto the bed"),
        Trouble::Floating => ("Not on the bed", "Put on the bed"),
        Trouble::Thin => ("Thinner than 0.8 mm, so it may break", ""),
        Trouble::Steep => ("Hangs over: turn on supports", ""),
    }
}

impl Editor {
    /// Whether this is something for a printer, and not a game or a video.
    pub(crate) fn prints(&self) -> bool {
        self.document().printer().is_some()
    }

    /// Begin with a bed, and something on it that has a hole.
    pub(crate) fn start_print(&mut self) {
        self.edit(Edit::SetPrinter(Some(Printer::default())));
        self.edit(Edit::AddGroup(Ready::Tag.objects()));
        self.set_up_print();
        self.fresh();
    }

    /// Have what is needed for something to print at hand, when this is that.
    pub(crate) fn set_up_print(&mut self) {
        if !self.prints() {
            return;
        }
        self.shelf.section = Section::Shapes;
        self.level.snaps = true;
        self.level.step = PRINT_STEPS[0];
        self.show_all_of_it();
    }

    /// Have the view show everything that is there, unless it does already.
    pub(crate) fn show_all_of_it(&mut self) {
        let ids: Vec<ObjectId> = self.document().objects().iter().map(Object::id).collect();
        let Some([low, high]) = self.document().bounds(&ids, self.frame) else {
            return;
        };
        let view = rndr_motion::View {
            camera: self.camera,
            size: [1.0, 1.0],
        };
        let is_seen = (0..8_u8).all(|corner| {
            let end = |bit: u8| f32::from((corner >> bit) & 1);
            let at = low + (high - low) * Vec3::new(end(0), end(1), end(2));
            let shown = view.project(at);
            shown.is_some_and(|at| at.iter().all(|along| (0.02..0.98).contains(along)))
        });
        let size = (high - low).length();
        // Something small in a view of all of the bed is as good as not there.
        if !is_seen || self.camera.distance > size * 6.0 {
            self.camera.target = (low + high) * 0.5;
            self.camera.distance = (size * 2.4).clamp(6.0, 50.0);
        }
    }

    /// Show the bed, and the holes in what they are in.
    pub(crate) fn cut_holes(&self, scene: &mut Scene3d) {
        let Some(printer) = self.document().printer() else {
            return;
        };
        let shows = !self.print.hides_holes;
        let mut shop = self.print.shop.borrow_mut();
        shop.show(scene, self.document(), self.frame, shows);
        if !shows {
            let cubes = std::mem::take(&mut scene.cubes);
            scene.cubes = self.without(cubes, self.document());
        }
        scene.floor = rndr_motion::Floor::None;
        // From below it would be in front of everything.
        if scene.camera.eye().y > 0.0 {
            let mut known = self.print.lines.borrow_mut();
            let (_, lines) = known
                .take_if(|(own, _)| *own == printer)
                .unwrap_or_else(|| (printer, lines(printer)));
            *known = Some((printer, lines.clone()));
            let room = printer.room();
            const THICK: f32 = 0.2;
            scene.cubes.push(Cube {
                // Just below, or it would flicker with what is on it.
                position: Vec3::NEG_Y * (THICK * 0.5 + 0.002),
                scale: room.with_y(THICK),
                color: BED,
                canvases: [(Face::Top, lines)].into(),
                ..Cube::default()
            });
        }
    }

    /// `cubes` with the holes too small to be seen or picked, but still in their places.
    fn without(&self, mut cubes: Vec<Cube>, document: &Document) -> Vec<Cube> {
        let objects = document.objects().iter();
        for (cube, _) in cubes.iter_mut().zip(objects).filter(|(_, o)| o.hole) {
            cube.scale = Vec3::splat(1e-6);
        }
        cubes
    }

    /// `scene` of what is there without the change that is being made, to put something
    /// on. That goes through holes.
    pub(crate) fn without_holes(&self, mut scene: Scene3d) -> Scene3d {
        if self.prints() {
            scene.cubes = self.without(scene.cubes, self.project.start());
        }
        scene
    }

    /// Add a hole to what is selected, or else to what was added last.
    pub(crate) fn add_hole(&mut self, shape: &Shape) {
        let selected = self.object().map(|o| match o.parent() {
            Some(on) if o.hole => on,
            _ => o.id(),
        });
        let objects = self.document().objects().iter();
        let last = objects
            .rev()
            .find(|o| !o.hole && o.parent().is_none())
            .map(Object::id);
        let on = selected.or(last);
        let edit = self.hole_in(shape, on, None);
        let count = self.document().objects().len();
        self.edit(edit);
        if self.document().objects().len() > count {
            self.select_new(count);
        }
    }

    /// Have a hole under the pointer, which is `at` in the view, while it is pulled out
    /// of the library.
    pub(crate) fn carry_hole(&mut self, shape: &Shape, at: [f32; 2], size: [f32; 2]) {
        let camera = self.seen();
        let view = rndr_motion::View { camera, size };
        let scene = self.without_holes(self.project.start().scene(self.frame, camera));
        let hit = scene.pick(view.share(at), view.aspect());
        let on = hit.and_then(|hit| {
            let id = self.project.start().objects().get(hit.cube)?.id();
            Some((id, view.place(at, hit.distance)))
        });
        let place = on.map(|(_, place)| place);
        let Some(place) = place.or_else(|| self.on_level(view, at, 0.0)) else {
            return;
        };
        let step = 1.0 / MM;
        let place = (place / step).round() * step;
        let edit = self.hole_in(shape, on.map(|(id, _)| id), Some(place));
        self.preview(edit);
    }

    /// Add a hole in `on`, and attach it to that.
    fn hole_in(&self, shape: &Shape, on: Option<ObjectId>, at: Option<Vec3>) -> Edit {
        let document = self.project.start();
        // Through what is attached to it as well.
        let bounds = on.and_then(|on| document.bounds(&[on], self.frame));
        let mut object = hole(shape, bounds, at);
        object.name = self.free_name("Hole", &Default::default());
        object.color = self.next_color();
        let id = document.next_id();
        let add = Edit::AddGroup(vec![(object, None)]);
        match on {
            Some(_) => Edit::All(vec![
                add,
                Edit::Attach {
                    id,
                    to: on,
                    frame: self.on_frame(),
                },
            ]),
            None => add,
        }
    }

    /// Find out what is wrong with it, once nothing is being pulled.
    pub(crate) fn check_print(&mut self) {
        if !self.prints() {
            self.print.checked = None;
            return;
        }
        if self.drag.is_some() || self.print.checked.as_ref() == Some(self.document()) {
            return;
        }
        let document = self.document().clone();
        let mut shop = self.print.shop.take();
        self.print.fixes = shop.check(&document, self.frame);
        let print = shop.print(&document, self.frame);
        self.print.size = print.as_ref().map_or([0.0; 3], |print| print.size());
        self.print.volume = print.map_or(0.0, |print| print.volume());
        self.print.shop.replace(shop);
        self.print.checked = Some(document);
    }

    pub(crate) fn fix(&mut self, at: usize) {
        let edit = self.print.fixes.get(at).and_then(|fix| fix.edit.clone());
        if let Some(edit) = edit {
            self.edit(edit);
        }
    }

    pub(crate) fn show_trouble(&mut self, at: usize) {
        let about = self.print.fixes.get(at).map(|fix| fix.about.clone());
        if let Some(about) = about {
            self.select_all(&about);
        }
    }

    /// How many troubles there are, other than what the program of the printer takes
    /// care of.
    fn troubles(&self) -> usize {
        let fixes = self.print.fixes.iter();
        fixes.filter(|fix| fix.trouble != Trouble::Steep).count()
    }

    /// How many of what a field shows are one in the document. What goes up is Z for a
    /// printer, and so what goes back is Y.
    pub(crate) fn times(&self, channel: Channel, axis: usize) -> f32 {
        if !self.prints() {
            return 1.0;
        }
        match (channel, axis) {
            (Channel::Object(Property::Scale), _) => MM,
            (Channel::Object(Property::Position), 2) => -MM,
            (Channel::Object(Property::Position), _) => MM,
            (Channel::Object(Property::Rotation), 2) => -1.0,
            _ => 1.0,
        }
    }

    /// The names of the axes, with which of the document's each is.
    pub(crate) fn axes(&self) -> Vec<(&'static str, usize)> {
        if self.prints() {
            AXES_UP.into()
        } else {
            AXES.into_iter().zip(0..).collect()
        }
    }

    pub(crate) fn channel_name(&self, channel: Channel) -> String {
        let name = timeline::name(channel);
        match channel {
            Channel::Object(Property::Position | Property::Scale) if self.prints() => {
                format!("{name} in mm")
            }
            _ => name.into(),
        }
    }

    pub(crate) fn step_name(&self) -> String {
        if self.prints() {
            format!("Step {} mm", (self.level.step * MM).round())
        } else {
            format!("Step {}", self.level.step)
        }
    }

    pub(crate) fn key_hints(&self) -> Vec<(&'static str, &'static str)> {
        let mut hints = HINTS.to_vec();
        if self.prints() {
            hints.retain(|(key, _)| !NOT_HERE.contains(key));
        }
        hints
    }

    pub(crate) fn bed_side(&self, side: usize) -> Option<f32> {
        let printer = self.document().printer()?;
        [printer.wide, printer.deep, printer.high]
            .get(side)
            .copied()
    }

    pub(crate) fn read_bed_side(&self, side: usize, text: &str) -> Option<Edit> {
        let mut printer = self.document().printer()?;
        let own = [&mut printer.wide, &mut printer.deep, &mut printer.high];
        *own.into_iter().nth(side)? = text.parse().ok()?;
        Some(Edit::SetPrinter(Some(printer)))
    }

    pub(crate) fn ask_for_print(&mut self, file: PrintFile) {
        self.told = None;
        if self.print.volume <= 0.0 {
            self.status = "There is nothing solid to print yet".into();
            return;
        }
        self.choose(crate::editor::Wanted::Print(file));
    }

    /// The question where a file for the printer goes.
    pub(crate) fn print_dialog(&self, file: PrintFile) -> FileDialog {
        let (folder, name) = self.beside();
        let name = name.unwrap_or_else(|| "My print".into());
        FileDialog::save()
            .title("Save a file for the printer")
            .filter(FileFilter::new("3D print", [file.ending()]))
            .file_name(format!("{name}.{}", file.ending()))
            .directory(folder)
    }

    /// Write a file for the program of a printer. It is of the kind that `path` says, or
    /// else of `kind`.
    pub fn save_print(&mut self, path: &Path, kind: PrintFile) {
        let end = path.extension().unwrap_or_default().to_ascii_lowercase();
        let both = [PrintFile::ThreeMf, PrintFile::Stl];
        let known = both.into_iter().find(|kind| end == kind.ending());
        let mut path = path.to_owned();
        if known.is_none() {
            let mut name = path.file_name().unwrap_or_default().to_owned();
            name.push(format!(".{}", kind.ending()));
            path.set_file_name(name);
            // Nobody was asked about this one.
            if path.exists() {
                self.status = format!("Can't save: there is a {} already", path.display());
                return;
            }
        }
        let document = self.document().clone();
        let print = self.print.shop.get_mut().print(&document, self.frame);
        let Some(print) = print else {
            self.status = "There is nothing solid to print yet".into();
            return;
        };
        let bytes = match known.unwrap_or(kind) {
            PrintFile::ThreeMf => print.to_3mf(),
            PrintFile::Stl => print.to_stl(),
        };
        match std::fs::write(&path, bytes) {
            Ok(()) => {
                let path = path.display();
                self.told = Some(format!(
                    "Saved {path}. Open it in the program of your printer."
                ));
            }
            Err(error) => self.status = format!("Can't save: {error}"),
        }
    }

    /// Whether it can be printed, at a glance.
    #[view]
    pub(crate) fn print_state(&self) -> View<Act> {
        let count = self.troubles();
        Button(
            match count {
                0 => String::from("Ready to print"),
                1 => String::from("1 thing to fix"),
                count => format!("{count} things to fix"),
            },
            icon = if count == 0 { Check } else { AlertTriangle },
            variant = Quiet,
            on_press = ShowPrint,
        )
    }

    #[view]
    pub(crate) fn print_button(&self) -> View<Act> {
        Button(
            "Save to print",
            icon = Download,
            variant = Primary,
            tooltip = "A 3MF file for the program of your printer",
            on_press = Act::Print(PrintFile::ThreeMf),
        )
    }

    #[view]
    pub(crate) fn holes_button(&self) -> View<Act> {
        Button(
            if self.print.hides_holes {
                "Holes hidden"
            } else {
                "Holes shown"
            },
            variant = if self.print.hides_holes {
                Secondary
            } else {
                Quiet
            },
            tooltip = "See it as it gets printed",
            on_press = ShowHoles,
        )
    }

    #[view]
    pub(crate) fn solid_or_hole(&self) -> View<Act> {
        let ids = self.selection();
        let holes = ids.iter().filter(|id| {
            let object = self.document().object(**id);
            object.is_some_and(|o| o.hole)
        });
        let holes = holes.count();
        Row {
            gap: style::SMALL,
            solid: Button(
                "Solid",
                icon = Shapes,
                variant = if holes == 0 { Secondary } else { Quiet },
                on_press = Act::Hole(false),
            ),
            hole: Button(
                "Hole",
                icon = Circle,
                variant = if holes == ids.len() { Secondary } else { Quiet },
                tooltip = "Cut it out of what it touches",
                on_press = Act::Hole(true),
            ),
        }
    }

    /// What there is to say about the print: what is wrong with it, how large it is, and
    /// what for.
    #[view]
    pub(crate) fn print_panel(&self) -> View<Act> {
        let [wide, high, deep] = self.print.size.map(|side| (side * 10.0).round() / 10.0);
        let weighs = (self.print.volume * PLA).ceil();
        let some = self.print.volume > 0.0;
        let own = [0, 1, 2].map(|side| self.bed_side(side).unwrap_or_default());
        Column {
            gap: style::WIDE,
            checks: Column {
                gap: style::PANEL,
                good: if self.troubles() == 0 {
                    Text("Ready to print", role = Label)
                },
                fix: for (at, fix) in self.print.fixes.iter().enumerate() {
                    Column {
                        key: at,
                        gap: style::SMALL,
                        what: Text(said(fix.trouble).0, role = Label),
                        about: if !fix.about.is_empty() {
                            Button(
                                self.names_of(&fix.about),
                                variant = Quiet,
                                tooltip = "Select it",
                                on_press = Act::ShowTrouble(at),
                            )
                        },
                        does: if fix.edit.is_some() {
                            Button(said(fix.trouble).1, on_press = Act::Fix(at))
                        },
                    }
                },
            },
            size: if some {
                Column {
                    gap: style::SMALL,
                    title: Text("Size", role = Label),
                    all: Text("{wide} × {deep} × {high} mm", role = Caption),
                    weighs: Text("At most {weighs} g of PLA", role = Caption),
                }
            },
            save: if some {
                Column {
                    gap: style::SMALL,
                    title: Text("File", role = Label),
                    kinds: Row {
                        gap: style::SMALL,
                        three: Button(
                            "3MF",
                            tooltip = "With its colors",
                            on_press = Act::Print(PrintFile::ThreeMf),
                        ),
                        stl: Button(
                            "STL",
                            tooltip = "Only the shape, for older programs",
                            on_press = Act::Print(PrintFile::Stl),
                        ),
                    },
                }
            },
            printer: Column {
                gap: style::SMALL,
                title: Text("Printer", role = Label),
                known: for (name, size) in PRINTERS {
                    Button(
                        name,
                        key = name,
                        variant = if size == own { Secondary } else { Quiet },
                        on_press = Act::Printer(Printer {
                            wide: size[0],
                            deep: size[1],
                            high: size[2],
                        }),
                    )
                },
                side: for (side, name) in SIDES.into_iter().enumerate() {
                    Row {
                        key: name,
                        align: Center,
                        justify: SpaceBetween,
                        name: Text("{name} in mm", role = Caption),
                        value: TextField(
                            name,
                            value = self.text(Field::Bed(side)),
                            width = 84,
                            on_change = Type(Field::Bed(side)),
                            on_submit = Submit(Field::Bed(side)),
                        ),
                    }
                },
            },
        }
    }
}
