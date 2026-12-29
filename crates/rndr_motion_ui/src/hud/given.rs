//! What a game says there is to see.

use rndr_core::Color;
use rndr_motion::glam::Vec3;
use rndr_motion::{Play, Score};

use super::look::HudLook;
use super::parts::{BossBar, Count, HeroCard, HudPart};
use super::shooter::Crosshair;
use super::sign::Sign;
use super::story::Title;

/// Where something of a [`Hud`] is on screen. What comes after something else in the same
/// place is below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum HudSpot {
    TopLeft,
    Top,
    TopRight,
    Left,
    Middle,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl HudSpot {
    pub(crate) const ALL: [Self; 9] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Left,
        Self::Middle,
        Self::Right,
        Self::BottomLeft,
        Self::Bottom,
        Self::BottomRight,
    ];

    /// How far to the right and down it is: 0, 1 or 2.
    pub(crate) fn cell(self) -> [u8; 2] {
        let at = self as u8;
        [at % 3, at / 3]
    }
}

/// A part, and where it is.
#[derive(Clone)]
pub(super) struct Put {
    pub spot: HudSpot,
    pub part: HudPart,
    /// How far off it is, when it isn't in line with the others.
    pub off: Option<[f32; 2]>,
    /// Which one of a [design](super::HudDesign) it is.
    pub id: Option<u32>,
}

impl Put {
    fn new(spot: HudSpot, part: HudPart, off: Option<[f32; 2]>) -> Self {
        Self {
            spot,
            part,
            off,
            id: None,
        }
    }
}

/// What shows over a game, for [`Player::hud`](crate::Player::hud).
///
/// It is made new after each step, and only says how things are now. What moves, flashes
/// and slides in is taken care of: a bar runs down when its number gets less, and a part
/// that wasn't there before comes in from the side.
#[derive(Clone, Default)]
pub struct Hud {
    pub(super) parts: Vec<Put>,
    pub(super) marks: Vec<(Vec3, Mark)>,
    pub(super) edge: Option<(Color, f32)>,
    pub(super) hits: bool,
    pub(super) aim: Option<Crosshair>,
    pub(super) dangers: Vec<Vec3>,
    pub(super) title: Option<Title>,
    pub(super) cinema: bool,
    pub(super) look: Option<HudLook>,
}

impl Hud {
    /// Have a part somewhere on screen: a [`HeroCard`], a [`Count`], any other part, or a
    /// view of `rndr_kit`.
    pub fn put(&mut self, spot: HudSpot, part: impl Into<HudPart>) -> &mut Self {
        self.parts.push(Put::new(spot, part.into(), None));
        self
    }

    /// Have a part right there, and not in line with the others of its `spot`. `off` is how
    /// far to the right and down it is from where the first one of those would be, in points
    /// of a window of 1280 by 800. A view of `rndr_kit` stays in line.
    pub fn put_at(&mut self, spot: HudSpot, off: [f32; 2], part: impl Into<HudPart>) -> &mut Self {
        self.parts.push(Put::new(spot, part.into(), Some(off)));
        self
    }

    /// The part that was put in first.
    #[cfg(feature = "editor")]
    pub(crate) fn take_part(self) -> Option<HudPart> {
        self.parts.into_iter().next().map(|put| put.part)
    }

    /// Show where something in the scene is. When that isn't in the picture, there is an
    /// arrow at the edge that says which way.
    pub fn mark(&mut self, at: Vec3, mark: Mark) -> &mut Self {
        self.marks.push((at, mark));
        self
    }

    /// Have a number fly off whoever is hit, which says how much health it took. Someone
    /// who falls with the first hit has none.
    pub fn hits(&mut self) -> &mut Self {
        self.hits = true;
        self
    }

    /// Light up the edges of the screen, from 0 to 1, such as for danger.
    pub fn edge(&mut self, color: Color, much: f32) -> &mut Self {
        self.edge = Some((color, much.clamp(0.0, 1.0)));
        self
    }

    /// Have something to aim with in the middle of the picture. It says by itself when an
    /// enemy is hit.
    pub fn aim(&mut self, crosshair: Crosshair) -> &mut Self {
        self.aim = Some(crosshair);
        self
    }

    /// Show which way something bad comes from, such as who just hit a hero. It is enough
    /// to say it once: it goes away by itself.
    pub fn danger(&mut self, from: Vec3) -> &mut Self {
        self.dangers.push(from);
        self
    }

    /// Have large words over a dark screen for as long as this is called. The rest makes
    /// room for them.
    pub fn title(&mut self, title: Title) -> &mut Self {
        self.title = Some(title);
        self
    }

    /// Have dark bars above and below as in a film, and nothing else but who speaks, for as
    /// long as this is called.
    pub fn cinema(&mut self) -> &mut Self {
        self.cinema = true;
        self
    }

    /// Have another look from now on than that of [`Player::look`](crate::Player::look),
    /// such as when the heroes get into a spaceship.
    pub fn look(&mut self, look: HudLook) -> &mut Self {
        self.look = Some(look);
        self
    }

    /// What a game shows when it doesn't say what: the health of its heroes and of its
    /// bosses, coins, lives, the time, and what [`Play::show`] shows. Go on from that
    /// with more.
    pub fn usual(&mut self, game: &Play) -> &mut Self {
        let Score {
            coins,
            all_coins,
            beaten,
            all_enemies,
            lives,
            seconds,
            is_game,
            ..
        } = game.score();
        let heroes = game.heroes();
        let mut corners = [
            HudSpot::TopLeft,
            HudSpot::TopRight,
            HudSpot::BottomLeft,
            HudSpot::BottomRight,
        ]
        .into_iter();
        let mut has_cards = false;
        for (who, name, part) in game.healths() {
            if heroes.contains(&who) {
                if let Some(corner) = corners.next() {
                    self.put(corner, HeroCard::of(game, who));
                    has_cards = true;
                }
            } else {
                self.put(HudSpot::Bottom, BossBar::new(name).health(part));
            }
        }
        let at = if has_cards {
            HudSpot::Top
        } else {
            HudSpot::TopLeft
        };
        if all_coins > 0 {
            let told = format!("{coins} of {all_coins}");
            self.put(at, Count::named("Coins", told).sign(Sign::Coin));
        }
        if all_enemies > 0 {
            let told = format!("{beaten} of {all_enemies}");
            self.put(at, Count::named("Beaten", told).sign(Sign::Skull));
        }
        if let Some(lives) = lives {
            self.put(at, Count::named("Lives", lives).sign(Sign::Heart));
        }
        for (name, value) in game.shown_counts() {
            self.put(at, Count::named(name, value));
        }
        if is_game {
            let at = if has_cards { at } else { HudSpot::TopRight };
            let seconds = seconds as u32;
            let told = format!("{}:{:02}", seconds / 60, seconds % 60);
            self.put(at, Count::named("Time", told).sign(Sign::Clock));
        }
        self.hits()
    }
}

/// A sign over a place in the scene, for [`Hud::mark`].
#[derive(Clone, Debug)]
pub struct Mark {
    pub(super) sign: Sign,
    pub(super) words: String,
    pub(super) color: Option<Color>,
    pub(super) is_near: bool,
}

impl Mark {
    /// With this sign, and how far away it is.
    pub fn new(sign: impl Into<Sign>) -> Self {
        Self {
            sign: sign.into(),
            words: String::new(),
            color: None,
            is_near: false,
        }
    }

    /// What it is called.
    pub fn words(mut self, words: impl Into<String>) -> Self {
        self.words = words.into();
        self
    }

    /// A colour of its own.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Only when it is in the picture, and without how far away it is.
    pub fn only_there(mut self) -> Self {
        self.is_near = true;
        self
    }
}
