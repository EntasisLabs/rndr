//! Scenes to start from, so that nobody has to begin with nothing.

use std::sync::{Arc, OnceLock};

use rndr_kit::{view, Size, View};
use rndr_motion::glam::Vec3;
use rndr_motion::{Document, Edit, Shape, SkyKind};

use crate::editor::{Act, Editor, Work};
use crate::moves::Motion;
use crate::picture::Picture;
use crate::pieces::Piece;
use crate::shelf::Thing;
use crate::style;

const CARD: [f32; 2] = [212.0, 150.0];
/// Cards beside each other.
const ACROSS: usize = 4;

/// A scene to start from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// Coins, a jump, an enemy and a goal.
    Adventure,
    /// Two players against enemies.
    Brawl,
    /// Something that moves, for a video.
    Movie,
    /// What shows over a game.
    Hud,
    /// Something to model, step by step.
    Model,
    /// Something for a 3D printer, on its bed.
    Print,
    /// Only a floor.
    Blank,
}

impl Start {
    /// Every one.
    pub const ALL: [Self; 7] = [
        Self::Adventure,
        Self::Brawl,
        Self::Movie,
        Self::Hud,
        Self::Model,
        Self::Print,
        Self::Blank,
    ];

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Adventure => "Adventure",
            Self::Brawl => "Co-op brawl",
            Self::Movie => "Animation",
            Self::Hud => "Game HUD",
            Self::Model => "3D model",
            Self::Print => "3D print",
            Self::Blank => "Blank",
        }
    }

    /// An editor with it.
    pub fn editor(self) -> Editor {
        let mut editor = Editor::empty();
        if self == Self::Print {
            editor.start_print();
            return editor;
        }
        if self == Self::Hud {
            editor.start_hud();
            return editor;
        }
        if self == Self::Model {
            editor.start_model();
            return editor;
        }
        let floor = || Thing::Piece(Piece::Floor);
        let piece = Thing::Piece;
        // How high the floor is.
        const TOP: f32 = 0.1;
        let things: Vec<(Thing, [f32; 3])> = match self {
            Self::Model | Self::Print | Self::Hud => Vec::new(),
            Self::Blank => vec![(floor(), [0.0; 3])],
            Self::Movie => vec![
                (floor(), [0.0; 3]),
                (Thing::Figure, [-1.0, TOP, 0.0]),
                (Thing::Shape(Shape::Sphere), [1.2, TOP, 0.0]),
            ],
            Self::Adventure => vec![
                (floor(), [0.0, 0.0, 0.0]),
                (floor(), [0.0, 0.0, -8.0]),
                (Thing::Player, [0.0, TOP, 3.0]),
                (piece(Piece::CoinRow), [0.0, TOP, 1.0]),
                (piece(Piece::Lava), [0.0, TOP, -1.5]),
                (piece(Piece::Stairs), [-2.5, TOP, -5.0]),
                (piece(Piece::Platform), [-2.5, TOP, -8.0]),
                (piece(Piece::CoinArc), [-2.5, TOP + 1.0, -8.0]),
                (Thing::Enemy, [2.0, TOP, -7.0]),
                (piece(Piece::Goal), [1.5, TOP, -10.5]),
            ],
            Self::Brawl => vec![
                (floor(), [-4.0, 0.0, 0.0]),
                (floor(), [4.0, 0.0, 0.0]),
                (Thing::Player, [-1.0, TOP, 2.5]),
                (Thing::Player, [1.0, TOP, 2.5]),
                (Thing::Enemy, [-4.0, TOP, -2.0]),
                (Thing::Enemy, [0.0, TOP, -2.5]),
                (Thing::Enemy, [4.0, TOP, -2.0]),
                (piece(Piece::Crates), [-6.0, TOP, 1.0]),
                (piece(Piece::Crates), [6.0, TOP, 0.0]),
                (piece(Piece::Wall), [-4.0, TOP, -3.75]),
                (piece(Piece::Wall), [0.0, TOP, -3.75]),
                (piece(Piece::Wall), [4.0, TOP, -3.75]),
            ],
        };
        for (thing, at) in things {
            let parts = editor.named(editor.parts(&thing), Vec3::from(at));
            editor.edit(Edit::AddGroup(parts));
        }
        editor.edit(Edit::PickSky(Some(SkyKind::Day)));
        if self == Self::Movie {
            // The ball was the last to come.
            let ball = editor.document().objects().last().map(|o| o.id());
            if let Some(id) = ball {
                editor.set_motion(&[id], Motion::Bounce);
            }
            editor.work = Work::Animate;
        }
        let far = editor.document().objects().len() > 40;
        editor.camera.distance = if far { 15.0 } else { 9.0 };
        editor.camera.target = match self {
            Self::Adventure => Vec3::new(0.0, 0.5, -3.0),
            _ => Vec3::Y * 0.5,
        };
        editor.fresh();
        editor
    }

    fn picture(self) -> Arc<Picture> {
        static ALL: OnceLock<Vec<Arc<Picture>>> = OnceLock::new();
        let all = ALL.get_or_init(|| {
            let picture = |start: Start| {
                let editor = match start {
                    Self::Model => crate::modeling::example(),
                    // It has one of its own.
                    Self::Hud => Editor::empty(),
                    _ => start.editor(),
                };
                Arc::new(Picture::of(editor.document()))
            };
            Start::ALL.map(picture).into()
        });
        let at = Self::ALL.iter().position(|start| *start == self);
        at.and_then(|at| all.get(at))
            .map_or_else(Arc::default, Arc::clone)
    }
}

impl Editor {
    /// Where everything begins: something to start from, or a file.
    #[view]
    pub(crate) fn start_screen(&self) -> View<Act> {
        let has_work = self.document() != &Document::default();
        Column {
            height: Fill,
            align: Center,
            justify: Center,
            gap: style::CARD,
            style: Style { fill: Canvas },
            title: Row {
                width: Size::Px((CARD[0] + style::PANEL) * ACROSS as f32 - style::PANEL),
                name: Text("What do you want to make?", role = Title),
            },
            cards: Column {
                width: Hug,
                gap: style::CARD,
                row: for (at, starts) in Start::ALL.chunks(ACROSS).enumerate() {
                    Row {
                        key: at,
                        width: Hug,
                        gap: style::PANEL,
                        card: for start in starts.iter().copied() {
                            Column {
                                key: start.name(),
                                width: Size::Px(CARD[0]),
                                gap: style::SMALL,
                                align: Center,
                                picture: self.start_picture(start),
                                begin: Button(start.name(), on_press = Act::Begin(start)),
                            }
                        },
                    }
                },
            },
            others: Row {
                width: Hug,
                gap: style::BAR,
                open: Button("Open a file…", icon = FolderOpen, on_press = Open),
                back: if has_work {
                    Button("Back", variant = Quiet, on_press = Act::Cancel)
                },
            },
            status: Text(self.status(), role = Caption),
        }
    }

    #[view]
    fn start_picture(&self, start: Start) -> View<Act> {
        let picture = start.picture();
        let hud = (start == Start::Hud).then(crate::hud_maker::first_picture);
        Canvas(
            "Picture of {start.name()}",
            width = Size::Px(CARD[0]),
            height = Size::Px(CARD[1]),
            draw = move |world, canvas, size| {
                style::card(world, canvas, size);
                picture.draw(canvas, size, 14.0);
                if let Some(paint) = &hud {
                    paint(world, canvas, size);
                }
            },
            on_pointer = StartPicture(start),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_start_is_whole_and_has_nothing_to_undo_or_save() {
        for start in Start::ALL {
            let editor = start.editor();
            assert_eq!(editor.status, "", "{start:?}");
            assert!(!editor.is_changed() && !editor.project.can_undo());
            // A HUD has a scene of its own behind it.
            let has_scene = !editor.document().objects().is_empty();
            assert_eq!(has_scene, editor.huds.is_none(), "{start:?}");
            assert_eq!(has_scene, start != Start::Hud);
            let plays = matches!(start, Start::Adventure | Start::Brawl);
            let is_scene = !editor.is_still();
            assert_eq!(
                editor.has_player(),
                plays || start == Start::Movie,
                "{start:?}"
            );
            assert_eq!(is_scene, !matches!(start, Start::Model | Start::Print));
        }
    }
}
