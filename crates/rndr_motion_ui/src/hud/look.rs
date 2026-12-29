//! What all of a HUD looks like: its colours, its edges and its fonts.

use rndr_core::{Color, TextEngine};
use rndr_render::ParleyText;
use rndr_ui::{Appearance, ColorPalette, Density, Token, TypeMetrics, TypeRamp, UiTheme};

use super::pen::mix;
use crate::style::hud::{arcade, clean, cozy, legend, visor, INK};

const FONTS: [&[u8]; 6] = [
    include_bytes!("../../fonts/BarlowCondensed-ExtraBoldItalic.ttf"),
    include_bytes!("../../fonts/BarlowCondensed-Bold.ttf"),
    include_bytes!("../../fonts/Cinzel-Bold.ttf"),
    include_bytes!("../../fonts/ChakraPetch-Bold.ttf"),
    include_bytes!("../../fonts/ChakraPetch-SemiBold.ttf"),
    include_bytes!("../../fonts/Fredoka-SemiBold.ttf"),
];

/// How the edges of a HUD are cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HudShape {
    /// Leaning over, as if in a hurry.
    #[default]
    Slanted,
    /// With round ends.
    Round,
    /// With the corners cut off.
    Cut,
}

/// What a HUD looks like. Everything a [`Player`](crate::Player) shows over its picture
/// goes by it, and so do its questions and its pause.
///
/// Start from one of the five, and change what should be different:
///
/// ```
/// use rndr_motion_ui::HudLook;
///
/// let look = HudLook { players: HudLook::legend().players, ..HudLook::arcade() };
/// assert_ne!(look, HudLook::arcade());
/// ```
///
/// What has two colours goes from the first one to the second.
#[derive(Clone, Debug, PartialEq)]
pub struct HudLook {
    /// How the edges are cut.
    pub shape: HudShape,
    /// The font of names, numbers and large words. It can be the family of any font file
    /// from [`Player::font`](crate::Player::font).
    pub font: String,
    /// The font of longer texts and small ones.
    pub small_font: String,
    /// Names and large words are all in capitals.
    pub capitals: bool,
    /// What is written.
    pub ink: Color,
    /// What is written and matters less.
    pub faint: Color,
    /// Behind everything, which can be seen through a little.
    pub back: Color,
    /// The thin line around things.
    pub edge: Color,
    /// How much light bright things give off, from 0 to 1.
    pub glow: f32,
    /// How much everything lags behind when the camera turns, from 0 to 1, as if it were in
    /// a helmet.
    pub sways: f32,
    /// The health of heroes.
    pub health: [Color; 2],
    /// The same, when little is left.
    pub low: [Color; 2],
    /// The health of enemies.
    pub foe: [Color; 2],
    /// What was just lost, which is still there for a moment.
    pub lost: Color,
    /// Anything else that fills up.
    pub power: [Color; 2],
    /// What is worth something: coins, goals, and what is ready.
    pub gold: Color,
    /// One for each player.
    pub players: [Color; 4],
}

impl Default for HudLook {
    fn default() -> Self {
        Self::arcade()
    }
}

impl HudLook {
    /// Bright and slanted, for fights and for speed. A [`Player`](crate::Player) has this
    /// one when it isn't told otherwise.
    pub fn arcade() -> Self {
        Self {
            shape: HudShape::Slanted,
            font: "Barlow Condensed ExtraBold".into(),
            small_font: "Barlow Condensed".into(),
            capitals: true,
            ink: INK[0],
            faint: INK[1],
            back: arcade::BACK,
            edge: arcade::EDGE,
            glow: 1.0,
            sways: 0.0,
            health: arcade::HEALTH,
            low: arcade::LOW,
            foe: arcade::FOE,
            lost: arcade::LOST,
            power: arcade::POWER,
            gold: arcade::GOLD,
            players: arcade::PLAYERS,
        }
    }

    /// Round and calm, for a game that is about the world and not about its numbers.
    pub fn clean() -> Self {
        Self {
            shape: HudShape::Round,
            font: "Inter".into(),
            small_font: "Inter".into(),
            capitals: false,
            ink: INK[0],
            faint: INK[1],
            back: clean::BACK,
            edge: clean::EDGE,
            glow: 0.0,
            sways: 0.0,
            health: clean::HEALTH,
            low: clean::LOW,
            foe: clean::FOE,
            lost: clean::LOST,
            power: clean::POWER,
            gold: clean::GOLD,
            players: clean::PLAYERS,
        }
    }

    /// Gold on dark wood, for castles and dragons.
    pub fn legend() -> Self {
        Self {
            shape: HudShape::Cut,
            font: "Cinzel".into(),
            small_font: "Inter".into(),
            capitals: false,
            ink: legend::INK[0],
            faint: legend::INK[1],
            back: legend::BACK,
            edge: legend::EDGE,
            glow: 0.25,
            sways: 0.0,
            health: legend::HEALTH,
            low: legend::LOW,
            foe: legend::FOE,
            lost: legend::LOST,
            power: legend::POWER,
            gold: legend::GOLD,
            players: legend::PLAYERS,
        }
    }

    /// Thin and bright, as in the helmet of someone who came from space.
    pub fn visor() -> Self {
        Self {
            shape: HudShape::Cut,
            font: "Chakra Petch".into(),
            small_font: "Chakra Petch SemiBold".into(),
            capitals: true,
            ink: visor::INK[0],
            faint: visor::INK[1],
            back: visor::BACK,
            edge: visor::EDGE,
            glow: 0.7,
            sways: 1.0,
            health: visor::HEALTH,
            low: visor::LOW,
            foe: visor::FOE,
            lost: visor::LOST,
            power: visor::POWER,
            gold: visor::GOLD,
            players: visor::PLAYERS,
        }
    }

    /// Soft and sweet, for farms, cats and good friends.
    pub fn cozy() -> Self {
        Self {
            shape: HudShape::Round,
            font: "Fredoka Light".into(),
            small_font: "Fredoka Light".into(),
            capitals: false,
            ink: cozy::INK[0],
            faint: cozy::INK[1],
            back: cozy::BACK,
            edge: cozy::EDGE,
            glow: 0.0,
            sways: 0.0,
            health: cozy::HEALTH,
            low: cozy::LOW,
            foe: cozy::FOE,
            lost: cozy::LOST,
            power: cozy::POWER,
            gold: cozy::GOLD,
            players: cozy::PLAYERS,
        }
    }

    /// The colour of a player, by their number from 0.
    pub fn player(&self, at: usize) -> Color {
        self.players[at % self.players.len()]
    }

    /// Buttons and dialogs that go with it.
    pub(crate) fn theme(&self) -> UiTheme {
        let dark = Appearance::Dark;
        let gold = self.gold.with_alpha(1.0);
        let palette = [
            (Token::Accent, gold),
            (Token::Hover, mix(gold, self.ink, 0.35)),
            (Token::Pressed, mix(gold, self.back.with_alpha(1.0), 0.25)),
            (Token::OnAccent, self.back.with_alpha(1.0)),
            (Token::Text, self.ink),
            (Token::Secondary, self.faint),
            (Token::Focus, self.ink),
        ]
        .into_iter()
        .fold(ColorPalette::default(), |palette, (token, color)| {
            palette.with(dark, token, color)
        });
        UiTheme {
            appearance: dark,
            density: Density::Comfortable,
            palette,
            // It is read from a sofa, not from a desk.
            ramp: TypeRamp {
                label: TypeMetrics::new(20.0, 28.0, 700),
                caption: TypeMetrics::new(15.0, 20.0, 700),
                title: TypeMetrics::new(34.0, 42.0, 700),
                ..TypeRamp::default()
            },
            ui_family: self.small_font.clone(),
            ..UiTheme::default()
        }
    }
}

/// Have the fonts of the looks, and those in `own`, in an application that can read font
/// files.
pub(crate) fn add_fonts(engine: &dyn TextEngine, own: &[Vec<u8>]) {
    if let Some(engine) = engine.as_any().downcast_ref::<ParleyText>() {
        let all = FONTS.into_iter().chain(own.iter().map(Vec::as_slice));
        all.for_each(|font| engine.register_bytes(font));
    }
}
