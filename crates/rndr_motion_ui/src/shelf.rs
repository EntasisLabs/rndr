//! The library: pictures of everything that can be added. Click one to add it, or pull
//! it into the view to say where it goes.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::f32::consts::FRAC_PI_2;
use std::sync::{Arc, OnceLock};

use rndr_core::Rect;
use rndr_kit::{view, Icon, PointerEvent, PointerKind, Size, View};
use rndr_motion::glam::Vec3;
use rndr_motion::{Copied, Edit, Face, Object, ObjectId, Project, Role, Shape, Track};

use crate::editor::{shape_name, Act, Drag, Editor, Mode};
use crate::figure;
use crate::maker::underside;
use crate::own::Own;
use crate::picture::Picture;
use crate::pieces::{read_color, Piece};
use crate::printing::Ready;
use crate::style;

/// The plain shapes that have an inside.
const SOLID: [Shape; 3] = [Shape::Cube, Shape::Sphere, Shape::Cylinder];
/// How large a picture in the library is.
const TILE: [f32; 2] = [64.0, 50.0];
/// How many are beside each other.
const ACROSS: usize = 3;
/// The shirts of players, in the order they are added.
const SHIRTS: [&str; 4] = ["#4a86e8", "#e8a33d", "#58b368", "#b565c9"];
const FOE: &str = "#c43f3f";

/// Something that can be added.
#[derive(Clone, Debug, PartialEq)]
pub enum Thing {
    /// Someone to play as. Each one more is for one more player.
    Player,
    /// Someone who goes after the players.
    Enemy,
    /// Someone to pose, who is only there in a game.
    Figure,
    /// A plain shape.
    Shape(Shape),
    /// Something smooth that goes from one cross-section to the next.
    Body,
    /// A ready-made piece of a level.
    Piece(Piece),
    /// A plain shape that is a hole in something to print.
    Hole(Shape),
    /// Something ready to print.
    Ready(Ready),
    /// Something that someone made, by where it is in My shapes.
    Kept(usize),
}

/// A part of the library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    /// What a level is made of.
    #[default]
    Level,
    /// Who is in it.
    People,
    /// Plain shapes, to make other things of.
    Shapes,
    /// Holes for something to print.
    Holes,
    /// Things that are ready to print.
    Ready,
}

impl Section {
    /// Every part for a game or a video.
    pub const ALL: [Self; 3] = [Self::Level, Self::People, Self::Shapes];
    /// Every part for something to print.
    pub const PRINT: [Self; 3] = [Self::Shapes, Self::Holes, Self::Ready];
    /// Every part for something to model.
    pub const MODEL: [Self; 1] = [Self::Shapes];

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Level => "Level",
            Self::People => "People",
            Self::Shapes => "Shapes",
            Self::Holes => "Holes",
            Self::Ready => "Things",
        }
    }

    /// What is in it, apart from what people made.
    pub fn things(self) -> Vec<Thing> {
        match self {
            Self::Level => Piece::ALL.map(Thing::Piece).into(),
            Self::People => vec![Thing::Player, Thing::Enemy, Thing::Figure],
            Self::Shapes => {
                let plain = Shape::ALL.map(Thing::Shape);
                plain.into_iter().chain([Thing::Body]).collect()
            }
            Self::Holes => SOLID.map(Thing::Hole).into(),
            Self::Ready => Ready::ALL.map(Thing::Ready).into(),
        }
    }
}

impl Thing {
    /// What people call it. What they made has a name of its own.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Player => "Player",
            Self::Enemy => "Enemy",
            Self::Figure => "Figure",
            Self::Body => "Body",
            Self::Shape(shape) | Self::Hole(shape) => shape_name(shape),
            Self::Ready(ready) => ready.name(),
            Self::Piece(piece) => piece.name(),
            Self::Kept(_) => "Shape",
        }
    }

    /// What it looks like.
    fn picture(&self) -> Arc<Picture> {
        static ALL: OnceLock<Vec<(Thing, Arc<Picture>)>> = OnceLock::new();
        let all = ALL.get_or_init(|| {
            let sections = Section::ALL.into_iter().chain(Section::PRINT);
            let things = sections.flat_map(Section::things);
            things
                .map(|thing| {
                    let mut project = Project::default();
                    // Refused parts would only be missing in the picture.
                    let _ = project.add_group(Editor::default().parts(&thing));
                    (thing, Arc::new(Picture::of(project.document())))
                })
                .collect()
        });
        let own = all.iter().find(|(thing, _)| thing == self);
        own.map_or_else(Arc::default, |(_, picture)| Arc::clone(picture))
    }
}

/// The pointer in the window, and where the view is.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Hand {
    pub at: [f32; 2],
    pub view: Option<Rect>,
}

impl Hand {
    /// Where the pointer is in the view, when it is over it.
    fn over(self) -> Option<([f32; 2], [f32; 2])> {
        let view = self.view?;
        let at = [self.at[0] - view.x, self.at[1] - view.y];
        let inside = at[0] >= 0.0 && at[1] >= 0.0 && at[0] < view.w && at[1] < view.h;
        inside.then_some((at, [view.w, view.h]))
    }
}

/// What the editor knows about the library.
#[derive(Default)]
pub(crate) struct Shelf {
    pub section: Section,
    /// Set by the window on every frame, since a picture only knows the pointer from
    /// its own corner.
    pub hand: Cell<Hand>,
    /// What was typed as the name for what is selected.
    pub keep_as: Option<String>,
    pub own: Own,
    /// What the things look like that people made.
    pictures: RefCell<Vec<(Arc<Copied>, Arc<Picture>)>>,
}

impl Editor {
    /// The objects of `thing`, standing where the axes meet.
    pub(crate) fn parts(&self, thing: &Thing) -> Vec<(Object, Option<usize>)> {
        let roles = || self.document().objects().iter().map(|o| o.role);
        let person = |name: &str, shirt: &str, role| {
            let shirt = read_color(shirt).unwrap_or(rndr_core::Color::WHITE);
            let mut parts = figure::figure(name, shirt);
            if let Some((body, _)) = parts.first_mut() {
                body.role = role;
            }
            parts
        };
        match thing {
            Thing::Player => {
                let before = roles().filter(|role| *role == Role::Hero).count();
                let mut parts = person("Player", SHIRTS[before % SHIRTS.len()], Role::Hero);
                // The game starts from behind, and so looks the way this view does.
                let quarters = (self.camera.yaw / FRAC_PI_2).round() as i32 + 2;
                if let Some((body, _)) = parts.first_mut() {
                    let turn = Vec3::Y * (90 * quarters.rem_euclid(4)) as f32;
                    body.rotation = Track::new(turn);
                }
                parts
            }
            Thing::Enemy => person("Enemy", FOE, Role::Enemy),
            Thing::Figure => figure::figure("Figure", self.next_color()),
            Thing::Shape(shape) => {
                let mut object = Object::new(shape.clone(), shape_name(shape), self.next_color());
                if self.prints() {
                    object = crate::printing::first(object);
                }
                vec![(object, None)]
            }
            Thing::Body => crate::modeling::body_object(self.next_color())
                .map(|mut object| {
                    if self.prints() {
                        object = crate::printing::first(object);
                    }
                    (object, None)
                })
                .into_iter()
                .collect(),
            Thing::Piece(piece) => piece.objects(self.document()),
            Thing::Hole(shape) => vec![(crate::printing::hole(shape, None, None), None)],
            Thing::Ready(ready) => ready.objects(),
            // It is more than its objects.
            Thing::Kept(_) => Vec::new(),
        }
    }

    /// Add `thing` where there is room for it.
    pub(crate) fn add(&mut self, thing: Thing) {
        if let Thing::Kept(index) = thing {
            let kept = self.my_shapes().nth(index).cloned();
            if let Some(kept) = kept {
                self.put_in(kept.what(), self.also_keep(&kept));
            }
            return;
        }
        let parts = self.parts(&thing);
        match thing {
            Thing::Shape(Shape::Plane) => self.add_plane(),
            Thing::Hole(shape) => self.add_hole(&shape),
            Thing::Piece(_) => {
                self.fit_pieces();
                self.add_parts(parts);
            }
            Thing::Body => {
                self.add_parts(parts);
                self.show_first_step();
            }
            _ => self.add_parts(parts),
        }
    }

    /// Have the cross-sections of a new body there to be pulled.
    fn show_first_step(&mut self) {
        self.mode = Mode::Handles(rndr_motion::Tool::Move);
        let made = self.made_one();
        self.model.step = made.and_then(|made| Some(made.design.steps.first()?.id));
    }

    /// The pointer on the picture of `thing`. A click adds it, and a pull into the view
    /// puts it down there.
    pub(crate) fn carry(&mut self, thing: Thing, event: PointerEvent) {
        match event.kind {
            PointerKind::Press if event.button == rndr_kit::PointerButton::Left => {
                self.finish_drag();
                self.pause();
                self.project.begin();
                self.drag = Some(Drag::Carry {
                    thing,
                    count: self.document().objects().len(),
                    from: event.at,
                    pulled: false,
                });
            }
            PointerKind::Drag => self.carry_on(event.at),
            PointerKind::Release => {
                let Some(Drag::Carry { pulled, count, .. }) = self.drag else {
                    return;
                };
                self.finish_drag();
                if !pulled {
                    self.add(thing);
                } else if self.document().objects().len() > count {
                    if let Thing::Piece(_) = thing {
                        self.fit_pieces();
                    }
                    self.select_new(count);
                    if thing == Thing::Body {
                        self.show_first_step();
                    }
                }
            }
            _ => {}
        }
    }

    fn carry_on(&mut self, at: [f32; 2]) {
        let Some(Drag::Carry {
            thing,
            from,
            pulled,
            ..
        }) = &mut self.drag
        else {
            return;
        };
        *pulled |= (at[0] - from[0]).hypot(at[1] - from[1]) >= crate::editor::CLICK;
        if !*pulled {
            return;
        }
        let thing = thing.clone();
        if let Thing::Hole(shape) = &thing {
            let shape = shape.clone();
            self.project.cancel();
            self.project.begin();
            if let Some((at, size)) = self.shelf.hand.get().over() {
                self.carry_hole(&shape, at, size);
            }
            return;
        }
        let place = self.shelf.hand.get().over();
        let place = place.and_then(|(at, size)| self.place_under(at, size));
        // Out of the view it isn't there.
        self.project.cancel();
        self.project.begin();
        let Some(place) = place else {
            return;
        };
        let edit = match thing {
            Thing::Kept(index) => {
                let Some(kept) = self.my_shapes().nth(index).cloned() else {
                    return;
                };
                let paste = Edit::Paste {
                    copied: Arc::clone(kept.what()),
                    by: place - underside(kept.what()),
                    frame: self.on_frame(),
                };
                match self.also_keep(&kept) {
                    Some(keep) => Edit::All(vec![keep, paste]),
                    None => paste,
                }
            }
            thing => Edit::AddGroup(self.named(self.parts(&thing), place)),
        };
        self.preview(edit);
    }

    /// What something that was put away looks like.
    fn picture_of(&self, what: &Arc<Copied>) -> Arc<Picture> {
        let mut pictures = self.shelf.pictures.borrow_mut();
        let known = pictures.iter().find(|(own, _)| Arc::ptr_eq(own, what));
        if let Some((_, picture)) = known {
            return Arc::clone(picture);
        }
        let mine = self.my_shapes();
        pictures.retain(|(own, _)| mine.clone().any(|kept| Arc::ptr_eq(kept.what(), own)));
        let picture = Arc::new(Picture::of(what.document()));
        pictures.push((Arc::clone(what), Arc::clone(&picture)));
        picture
    }

    /// The place in the scene under `at` in the view: on top of something, or on the
    /// ground.
    fn place_under(&self, at: [f32; 2], size: [f32; 2]) -> Option<Vec3> {
        let camera = self.seen();
        let view = rndr_motion::View { camera, size };
        let scene = self.without_holes(self.project.start().scene(self.frame, camera));
        let hit = scene.pick(view.share(at), view.aspect());
        let on = hit
            .filter(|hit| hit.face == Face::Top)
            .map(|hit| view.place(at, hit.distance));
        let place = on.or_else(|| self.on_level(view, at, 0.0))?;
        let grid = self.grid();
        Some((place / grid).round().with_y(0.0) * grid + Vec3::Y * place.y)
    }

    /// Pieces are made to meet on the grid.
    fn fit_pieces(&mut self) {
        if !self.level.chosen {
            self.level.snaps = true;
        }
    }

    /// `parts` with names that are free, and with the middle of their underside `at`.
    pub(crate) fn named(
        &self,
        mut parts: Vec<(Object, Option<usize>)>,
        at: Vec3,
    ) -> Vec<(Object, Option<usize>)> {
        let [low, high] = bounds(&parts).unwrap_or_default();
        let by = at - ((low + high) * 0.5).with_y(low.y);
        let mut names: HashSet<String> = HashSet::new();
        let one = parts.len() == 1 && self.prints();
        for (object, on) in &mut parts {
            if one {
                *object = crate::printing::standing(object.clone());
            }
            if on.is_none() {
                object.name = self.free_name(&object.name, &names);
                names.insert(object.name.clone());
                *object = object.clone().at(object.position.at(0.0) + by);
            }
        }
        parts
    }

    #[view]
    pub(crate) fn library(&self) -> View<Act> {
        let has_own = self.shelf.section == Section::Shapes && self.my_shapes().next().is_some();
        let prints = self.prints();
        let sections = if prints {
            &Section::PRINT[..]
        } else if self.models() {
            &Section::MODEL[..]
        } else {
            &Section::ALL[..]
        };
        let sections = sections.iter().copied();
        let mut things = self.shelf.section.things();
        // It has no inside.
        let still = self.is_still();
        things.retain(|thing| !still || *thing != Thing::Shape(Shape::Plane));
        Column {
            gap: style::BAR,
            sections: Row {
                gap: style::TIGHT,
                section: for section in sections {
                    Button(
                        section.name(),
                        key = section.name(),
                        variant = if self.shelf.section == section {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = Act::Browse(section),
                    )
                },
            },
            make: if self.shelf.section == Section::Shapes {
                self.make_tile()
            },
            person: if self.shelf.section == Section::People {
                Button(
                    "Make a person",
                    icon = User,
                    variant = Primary,
                    tooltip = "Their body, face and clothes",
                    on_press = MakePerson,
                )
            },
            own: if has_own {
                self.own_shapes()
            },
            // Or they would seem to be among those.
            plain: if has_own {
                Text("Plain shapes", role = Overline)
            },
            rows: for (at, things) in things.chunks(ACROSS).enumerate() {
                Row {
                    key: at,
                    gap: style::SMALL,
                    thing: for thing in things {
                        Column {
                            key: thing.name(),
                            width: Size::Px(TILE[0]),
                            tile: self.tile(thing.clone(), thing.name(), thing.picture()),
                        }
                    },
                }
            },
            import: if !still {
                Button(
                    "Add a model…",
                    icon = Upload,
                    tooltip = "GLB, GLTF, VRM, FBX",
                    on_press = Import,
                )
            },
        }
    }

    #[view]
    fn tile(&self, thing: Thing, name: &str, picture: Arc<Picture>) -> View<Act> {
        let carried = thing.clone();
        Column {
            align: Center,
            gap: style::TIGHT,
            picture: Canvas(
                name,
                width = Size::Px(TILE[0]),
                height = Size::Px(TILE[1]),
                draw = move |world, canvas, size| {
                    style::card(world, canvas, size);
                    picture.draw(canvas, size, 6.0);
                },
                on_pointer = move |event| Act::Carry(carried.clone(), event),
            ),
            add: Button(name, variant = Quiet, on_press = Act::Add(thing)),
        }
    }

    /// Where a new shape starts.
    #[view]
    fn make_tile(&self) -> View<Act> {
        Button(
            "Make a shape",
            icon = Pencil,
            variant = Primary,
            tooltip = "Draw it, get it in 3D",
            on_press = MakeShape,
        )
    }

    /// What people made, with a way to change each and to throw it away.
    #[view]
    fn own_shapes(&self) -> View<Act> {
        let kept: Vec<_> = self.my_shapes().enumerate().collect();
        Column {
            gap: style::BAR,
            title: Text("My shapes", role = Overline),
            rows: for (at, some) in kept.chunks(ACROSS).enumerate() {
                Row {
                    key: at,
                    gap: style::SMALL,
                    thing: for (index, kept) in some.iter().copied() {
                        Column {
                            key: index,
                            width: Size::Px(TILE[0]),
                            align: Center,
                            tile: self.tile(
                                Thing::Kept(index),
                                &short(&kept.name),
                                self.picture_of(kept.what()),
                            ),
                            does: Row {
                                width: Hug,
                                change: if kept.form().is_some_and(|form| form.sketch().is_some()) {
                                    IconButton(
                                        Pencil,
                                        label = "Change {kept.name}",
                                        tooltip = "Change its shape",
                                        on_press = Act::ChangeKept(index),
                                    )
                                },
                                forget: IconButton(
                                    Trash2,
                                    label = "Remove {kept.name}",
                                    tooltip = "Out of the library",
                                    on_press = Act::Forget(index),
                                ),
                            },
                        }
                    },
                }
            },
        }
    }

    /// The picture beside the name of an object in the list.
    pub(crate) fn icon_of(&self, id: ObjectId) -> Icon {
        let document = self.document();
        let bone = document.object(id).is_some_and(|o| o.shape == Shape::Bone);
        if self.prints() && document.object(id).is_some_and(|o| o.hole) {
            return Icon::Circle;
        }
        let parts = document.objects().iter().any(|o| o.parent() == Some(id));
        match document.role(id) {
            Role::Hero => Icon::User,
            Role::Enemy => Icon::Zap,
            Role::Coin => Icon::Coins,
            Role::Danger => Icon::AlertTriangle,
            Role::Goal => Icon::Flag,
            Role::Checkpoint => Icon::MapPin,
            Role::Door => Icon::LogIn,
            Role::Solid | Role::Scenery | Role::Loose if bone => Icon::User,
            Role::Solid | Role::Scenery | Role::Loose if parts => Icon::Shapes,
            Role::Solid | Role::Scenery | Role::Loose => Icon::Square,
        }
    }

    /// Whether what is dragged in the view now is moved with the hand.
    pub(crate) fn moves_by_hand(&self) -> bool {
        self.mode == Mode::Handles(rndr_motion::Tool::Move) && !self.attaching
    }
}

/// As much of a name as fits below a picture.
fn short(name: &str) -> String {
    const FITS: usize = 8;
    if name.chars().count() <= FITS {
        return name.to_owned();
    }
    let start: String = name.chars().take(FITS - 1).collect();
    format!("{}…", start.trim_end())
}

/// The corners of the box around `parts`. Coins are above the ground, and stay so.
pub(crate) fn bounds(parts: &[(Object, Option<usize>)]) -> Option<[Vec3; 2]> {
    let mut alone = Project::default();
    alone.add_group(parts.to_vec()).ok()?;
    let alone = alone.document();
    let ids: Vec<ObjectId> = alone.objects().iter().map(Object::id).collect();
    let [low, high] = alone.bounds(&ids, 0.0)?;
    Some([low.with_y(low.y.min(0.0)), high])
}
