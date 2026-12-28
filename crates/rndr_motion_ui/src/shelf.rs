//! The library: pictures of everything that can be added. Click one to add it, or pull
//! it into the view to say where it goes.

use std::cell::Cell;
use std::collections::HashSet;
use std::f32::consts::FRAC_PI_2;
use std::sync::{Arc, OnceLock};

use rndr_core::Rect;
use rndr_kit::{view, Icon, PointerEvent, PointerKind, Size, View};
use rndr_motion::glam::Vec3;
use rndr_motion::{Face, Object, ObjectId, Project, Role, Shape, Track};

use crate::editor::{shape_name, Act, Drag, Editor, Mode};
use crate::figure;
use crate::picture::Picture;
use crate::pieces::{read_color, Piece};
use crate::style;

/// How large a picture in the library is.
const TILE: [f32; 2] = [64.0, 50.0];
/// How many are beside each other.
const ACROSS: usize = 3;
/// The shirts of players, in the order they are added.
const SHIRTS: [&str; 4] = ["#4a86e8", "#e8a33d", "#58b368", "#b565c9"];
const FOE: &str = "#c43f3f";

/// Something that can be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    /// Someone to play as. Each one more is for one more player.
    Player,
    /// Someone who goes after the players.
    Enemy,
    /// Someone to pose, who is only there in a game.
    Figure,
    /// A plain shape.
    Shape(Shape),
    /// A ready-made piece of a level.
    Piece(Piece),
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
}

impl Section {
    /// Every part.
    pub const ALL: [Self; 3] = [Self::Level, Self::People, Self::Shapes];

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Level => "Level",
            Self::People => "People",
            Self::Shapes => "Shapes",
        }
    }

    /// What is in it.
    pub fn things(self) -> Vec<Thing> {
        match self {
            Self::Level => Piece::ALL.map(Thing::Piece).into(),
            Self::People => vec![Thing::Player, Thing::Enemy, Thing::Figure],
            Self::Shapes => Shape::ALL.map(Thing::Shape).into(),
        }
    }
}

impl Thing {
    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Player => "Player",
            Self::Enemy => "Enemy",
            Self::Figure => "Figure",
            Self::Shape(shape) => shape_name(shape),
            Self::Piece(piece) => piece.name(),
        }
    }

    /// What it looks like.
    fn picture(self) -> Arc<Picture> {
        static ALL: OnceLock<Vec<(Thing, Arc<Picture>)>> = OnceLock::new();
        let all = ALL.get_or_init(|| {
            let things = Section::ALL.into_iter().flat_map(Section::things);
            things
                .map(|thing| {
                    let mut project = Project::default();
                    // Refused parts would only be missing in the picture.
                    let _ = project.add_group(Editor::default().parts(thing));
                    (thing, Arc::new(Picture::of(project.document())))
                })
                .collect()
        });
        let own = all.iter().find(|(thing, _)| *thing == self);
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
}

impl Editor {
    /// The objects of `thing`, standing where the axes meet.
    pub(crate) fn parts(&self, thing: Thing) -> Vec<(Object, Option<usize>)> {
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
                let object = Object::new(shape, shape_name(shape), self.next_color());
                vec![(object, None)]
            }
            Thing::Piece(piece) => piece.objects(self.document()),
        }
    }

    /// Add `thing` where there is room for it.
    pub(crate) fn add(&mut self, thing: Thing) {
        let parts = self.parts(thing);
        match thing {
            Thing::Shape(Shape::Plane) => self.add_plane(),
            Thing::Piece(_) => {
                self.fit_pieces();
                self.add_parts(parts);
            }
            _ => self.add_parts(parts),
        }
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
        let thing = *thing;
        let place = self.shelf.hand.get().over();
        let place = place.and_then(|(at, size)| self.place_under(at, size));
        // Out of the view it isn't there.
        self.project.cancel();
        self.project.begin();
        let Some(place) = place else {
            return;
        };
        let parts = self.named(self.parts(thing), place);
        let edit = rndr_motion::Edit::AddGroup(parts);
        self.preview(edit);
    }

    /// The place in the scene under `at` in the view: on top of something, or on the
    /// ground.
    fn place_under(&self, at: [f32; 2], size: [f32; 2]) -> Option<Vec3> {
        let camera = self.seen();
        let view = rndr_motion::View { camera, size };
        let scene = self.project.start().scene(self.frame, camera);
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
        for (object, on) in &mut parts {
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
        Column {
            gap: style::BAR,
            sections: Row {
                gap: style::TIGHT,
                section: for section in Section::ALL {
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
            rows: for (at, things) in self.shelf.section.things().chunks(ACROSS).enumerate() {
                Row {
                    key: at,
                    gap: style::SMALL,
                    thing: for thing in things.iter().copied() {
                        Column {
                            key: thing.name(),
                            width: Size::Px(TILE[0]),
                            tile: self.tile(thing),
                        }
                    },
                }
            },
            import: Button(
                "Add a model…",
                icon = Upload,
                hint = "GLB, GLTF, VRM, FBX",
                on_press = Import,
            ),
        }
    }

    #[view]
    fn tile(&self, thing: Thing) -> View<Act> {
        let picture = thing.picture();
        Column {
            align: Center,
            gap: style::TIGHT,
            picture: Canvas(
                thing.name(),
                width = Size::Px(TILE[0]),
                height = Size::Px(TILE[1]),
                draw = move |world, canvas, size| {
                    style::card(world, canvas, size);
                    picture.draw(canvas, size, 6.0);
                },
                on_pointer = Carry(thing),
            ),
            add: Button(thing.name(), variant = Quiet, on_press = Act::Add(thing)),
        }
    }

    /// The picture beside the name of an object in the list.
    pub(crate) fn icon_of(&self, id: ObjectId) -> Icon {
        let document = self.document();
        let bone = document.object(id).is_some_and(|o| o.shape == Shape::Bone);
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

/// The corners of the box around `parts`. Coins are above the ground, and stay so.
pub(crate) fn bounds(parts: &[(Object, Option<usize>)]) -> Option<[Vec3; 2]> {
    let mut alone = Project::default();
    alone.add_group(parts.to_vec()).ok()?;
    let alone = alone.document();
    let ids: Vec<ObjectId> = alone.objects().iter().map(Object::id).collect();
    let [low, high] = alone.bounds(&ids, 0.0)?;
    Some([low.with_y(low.y.min(0.0)), high])
}
