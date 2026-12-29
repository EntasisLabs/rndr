//! All that can be in a [`HudDesign`](super::HudDesign), and what can be set about it. The
//! file, the editor and `HUDS.md` all go by this.

use rndr_core::Icon;

use super::super::HudSpot;

/// What a part of a design is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Hero,
    Boss,
    Moves,
    Combo,
    Ammo,
    Count,
    Meter,
    Clock,
    Rank,
    Dial,
    Map,
    Compass,
    Mark,
    Goals,
    News,
    Board,
    Bag,
    Key,
    Words,
    Picture,
    Letter,
    Chat,
    Title,
    Film,
    Aim,
    Hits,
    Danger,
    Edge,
}

/// Where a kind is in the library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    Fight,
    Numbers,
    Places,
    Lists,
    Story,
    Screen,
}

#[cfg(feature = "editor")]
impl Group {
    pub const ALL: [(Self, &'static str); 6] = [
        (Self::Fight, "Fights"),
        (Self::Numbers, "Numbers"),
        (Self::Places, "Maps"),
        (Self::Lists, "Lists"),
        (Self::Story, "Words and pictures"),
        (Self::Screen, "All over the screen"),
    ];
}

/// What a setting is.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Takes {
    /// Words, with values such as `{coins}` in them.
    Text,
    /// The same, with several lines.
    Long,
    /// A number, or a value such as `{fuel}`.
    Value,
    /// A number that stays: from, to, by how much, and what it is by itself.
    Number([f32; 4]),
    /// Yes or no.
    Yes,
    /// One of these. Without any it is the first.
    One(&'static [&'static str]),
    /// The name of a [`Sign`](super::super::Sign).
    Sign,
    /// `#rrggbb`, or a colour of the look such as `gold`.
    Color,
    /// The name of a picture in the design.
    Picture,
    /// The name of something in the scene.
    Thing,
    /// What a [`Player::action`](crate::Player::action) is called.
    Action,
    /// Several of something that has settings of its own. It says what one is called.
    List(&'static str, &'static [Field]),
}

/// Something to set about a part.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(
    not(feature = "editor"),
    allow(dead_code, reason = "only the studio tells people")
)]
pub(crate) struct Field {
    /// What it is called in a file.
    pub key: &'static str,
    /// What it is called for people.
    pub name: &'static str,
    pub takes: Takes,
    /// What it does, in a few words.
    pub told: &'static str,
}

const fn field(key: &'static str, name: &'static str, takes: Takes, told: &'static str) -> Field {
    Field {
        key,
        name,
        takes,
        told,
    }
}

/// A kind of part.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(
    not(feature = "editor"),
    allow(dead_code, reason = "only the studio tells people")
)]
pub(crate) struct About {
    pub kind: Kind,
    /// What it is called in a file.
    pub key: &'static str,
    /// What it is called for people.
    pub name: &'static str,
    pub icon: Icon,
    pub group: Group,
    /// Where a new one goes. `None` for what is all over the screen.
    pub spot: Option<HudSpot>,
    pub told: &'static str,
    pub fields: &'static [Field],
    /// A new one, as in a file, and values to try it with.
    pub new: [&'static str; 2],
}

use Takes::{Action, Color, List, Long, Number, One, Picture, Sign, Text, Thing, Value, Yes};

const PLAYER: Field = field(
    "player",
    "Player",
    Number([1.0, 4.0, 1.0, 1.0]),
    "Which one, from 1. Without that many it doesn't show",
);
const PLACES: Field = field(
    "places",
    "Places",
    List(
        "place",
        &[
            field("thing", "What", Thing, "Its name in the scene"),
            field("sign", "Sign", Sign, "On the map"),
            field("color", "Colour", Color, "Of the sign"),
        ],
    ),
    "Things in the scene to have a sign for",
);

/// Every kind, in the order of the library.
pub(crate) const ALL: [About; 28] = [
    About {
        kind: Kind::Hero,
        key: "hero",
        name: "Hero",
        icon: Icon::User,
        group: Group::Fight,
        spot: Some(HudSpot::TopLeft),
        told: "A player: their face, name and health. The health is that of the game",
        fields: &[
            PLAYER,
            field("name", "Name", Text, "Without one it is what they are called in the scene"),
            field("picture", "Face", Picture, "Without one there is a sign or a letter"),
            field("sign", "Sign", Sign, "In place of a face"),
            field("power", "Power", Value, "A second bar, from 0 to 1"),
            field("lives", "Lives", Value, "As hearts, up to 5"),
            field("color", "Colour", Color, "Without one it is that of the player"),
            field(
                "badges",
                "Badges",
                List(
                    "badge",
                    &[
                        field("sign", "Sign", Sign, ""),
                        field("left", "Time left", Value, "From 0 to 1. At 0 it is gone"),
                    ],
                ),
                "What goes on with them for a while, such as being on fire",
            ),
        ],
        new: [r#"{"power":"{power}"}"#, r#"{"power":0.6}"#],
    },
    About {
        kind: Kind::Boss,
        key: "boss",
        name: "Boss",
        icon: Icon::Shield,
        group: Group::Fight,
        spot: Some(HudSpot::Bottom),
        told: "The health of an enemy, all across. It is there while the game shows that of one, with show_health",
        fields: &[
            field("name", "Name", Text, "Without one it is what the game calls them"),
            field("title", "Known for", Text, "Such as \"Lord of the docks\""),
            field("parts", "Parts", Number([1.0, 10.0, 1.0, 1.0]), "Marks that cut the bar"),
        ],
        new: [r#"{"title":"Lord of the docks","parts":3}"#, "{}"],
    },
    About {
        kind: Kind::Moves,
        key: "moves",
        name: "Moves",
        icon: Icon::Zap,
        group: Group::Fight,
        spot: Some(HudSpot::BottomLeft),
        told: "What a player can do, each with its key or button",
        fields: &[
            PLAYER,
            field(
                "moves",
                "Moves",
                List(
                    "move",
                    &[
                        field("sign", "Sign", Sign, ""),
                        field("action", "Action", Action, "What the game calls it. Its key shows below"),
                        field("waits", "Seconds to wait", Value, "Until it can be used again"),
                        field("of", "Out of", Value, "How many seconds that was at first"),
                        field("full", "Charged", Value, "From 0 to 1. Once it is full, it shines"),
                        field("left", "How many left", Value, ""),
                    ],
                ),
                "",
            ),
        ],
        new: [
            r#"{"moves":[{"sign":"fist","action":"punch"},{"sign":"shield","action":"block"},{"sign":"boot","action":"jump","waits":"{kick waits}","of":3}]}"#,
            r#"{"kick waits":1.2}"#,
        ],
    },
    About {
        kind: Kind::Combo,
        key: "combo",
        name: "Combo",
        icon: Icon::Star,
        group: Group::Fight,
        spot: Some(HudSpot::Left),
        told: "Hits in a row. With less than two there is nothing to see",
        fields: &[
            field("hits", "Hits", Value, ""),
            field("left", "Time left", Value, "For the next one, from 0 to 1"),
            field("cheers", "Cheers", Text, "In place of \"Nice\", \"Great\" and so on"),
        ],
        new: [
            r#"{"hits":"{combo}","left":"{combo time}"}"#,
            r#"{"combo":12,"combo time":0.7}"#,
        ],
    },
    About {
        kind: Kind::Ammo,
        key: "ammo",
        name: "Ammo",
        icon: Icon::Rocket,
        group: Group::Fight,
        spot: Some(HudSpot::BottomRight),
        told: "Shots that are left",
        fields: &[
            field("name", "Name", Text, "Of the weapon"),
            field("now", "Shots", Value, ""),
            field("of", "Out of", Value, "How many it takes"),
            field("spare", "Spare", Value, "How many more there are"),
            field("loads", "Loads", Value, "How far that is, from 0 to 1. At 0 or 1 it doesn't"),
        ],
        new: [
            r#"{"name":"Pulse rifle","now":"{shots}","of":24,"spare":"{spare}"}"#,
            r#"{"shots":18,"spare":90}"#,
        ],
    },
    About {
        kind: Kind::Count,
        key: "count",
        name: "Count",
        icon: Icon::Circle,
        group: Group::Numbers,
        spot: Some(HudSpot::Top),
        told: "A number or a word, which jumps when it changes. Several go beside each other",
        fields: &[
            field("sign", "Sign", Sign, ""),
            field("name", "Name", Text, "Before the number"),
            field("value", "Shows", Text, "Such as \"{coins} of {all coins}\""),
        ],
        new: [r#"{"sign":"coin","value":"{coins}"}"#, r#"{"coins":12}"#],
    },
    About {
        kind: Kind::Meter,
        key: "meter",
        name: "Bar",
        icon: Icon::Minus,
        group: Group::Numbers,
        spot: Some(HudSpot::BottomLeft),
        told: "A bar for anything that fills up or runs out",
        fields: &[
            field("name", "Name", Text, ""),
            field("sign", "Sign", Sign, ""),
            field("value", "Shows", Value, ""),
            field("of", "Full at", Value, "Without it that is 1"),
            field("color", "Colour", Color, ""),
        ],
        new: [
            r#"{"name":"Fuel","sign":"flame","value":"{fuel}","of":100}"#,
            r#"{"fuel":64}"#,
        ],
    },
    About {
        kind: Kind::Clock,
        key: "clock",
        name: "Clock",
        icon: Icon::Clock,
        group: Group::Numbers,
        spot: Some(HudSpot::Top),
        told: "Time that is left, in large numbers. The last ten seconds are red",
        fields: &[
            field("seconds", "Seconds left", Value, ""),
            field("name", "Name", Text, "Above it, such as \"Round 2\""),
        ],
        new: [
            r#"{"seconds":"{time left}","name":"Round 1"}"#,
            r#"{"time left":42}"#,
        ],
    },
    About {
        kind: Kind::Rank,
        key: "rank",
        name: "Level",
        icon: Icon::ArrowUp,
        group: Group::Numbers,
        spot: Some(HudSpot::TopLeft),
        told: "Which level someone is, and how far it is to the next",
        fields: &[
            field("level", "Level", Value, ""),
            field("value", "Shows", Value, "How much of the next one there is"),
            field("of", "Full at", Value, "Without it that is 1"),
            field("name", "Name", Text, "Such as \"Wanderer\""),
        ],
        new: [
            r#"{"level":"{rank}","value":"{xp}","of":100,"name":"Wanderer"}"#,
            r#"{"rank":7,"xp":40}"#,
        ],
    },
    About {
        kind: Kind::Dial,
        key: "dial",
        name: "Dial",
        icon: Icon::RefreshCw,
        group: Group::Numbers,
        spot: Some(HudSpot::BottomRight),
        told: "A dial with a needle, for speed",
        fields: &[
            field("value", "Shows", Value, ""),
            field("of", "At most", Value, "Without it that is 100"),
            field("unit", "Unit", Text, "Such as \"km/h\""),
            field("gear", "Gear", Text, "Below that, large"),
            field("hot", "Red from", Number([0.0, 1.0, 0.05, 1.0]), "What part of it"),
        ],
        new: [
            r#"{"value":"{speed}","of":200,"unit":"km/h","gear":"{gear}","hot":0.8}"#,
            r#"{"speed":120,"gear":3}"#,
        ],
    },
    About {
        kind: Kind::Map,
        key: "map",
        name: "Map",
        icon: Icon::Compass,
        group: Group::Places,
        spot: Some(HudSpot::TopRight),
        told: "The level from above, with everyone in it. Nobody has to draw it",
        fields: &[
            field("shape", "Shape", One(&["map", "radar", "large"]), "A radar is round and has no walls. A large one is for the middle"),
            field("far", "How far", Number([4.0, 80.0, 1.0, 14.0]), "To its edge"),
            field("name", "Name", Text, "Where this is"),
            field("north", "North is up", Yes, "Otherwise up is where the camera looks"),
            PLACES,
        ],
        new: [r#"{"far":14}"#, "{}"],
    },
    About {
        kind: Kind::Compass,
        key: "compass",
        name: "Compass",
        icon: Icon::Navigation,
        group: Group::Places,
        spot: Some(HudSpot::Top),
        told: "Which way the camera looks",
        fields: &[PLACES],
        new: ["{}", "{}"],
    },
    About {
        kind: Kind::Mark,
        key: "mark",
        name: "Marker",
        icon: Icon::Flag,
        group: Group::Places,
        spot: None,
        told: "A sign over something in the scene. When that is out of view, an arrow says which way it is",
        fields: &[
            field("thing", "What", Thing, "Its name in the scene. All with that name have one"),
            field("sign", "Sign", Sign, ""),
            field("words", "Words", Text, ""),
            field("color", "Colour", Color, ""),
            field("near", "Only in view", Yes, "And without how far away it is"),
        ],
        new: [r#"{"sign":"flag","words":"Here"}"#, "{}"],
    },
    About {
        kind: Kind::Goals,
        key: "goals",
        name: "Goals",
        icon: Icon::Check,
        group: Group::Lists,
        spot: Some(HudSpot::Right),
        told: "What there is to do",
        fields: &[
            field("title", "Title", Text, ""),
            field(
                "goals",
                "Goals",
                List(
                    "goal",
                    &[
                        field("words", "What to do", Text, ""),
                        field("done", "Done", Value, "How often. Once is enough without the next one"),
                        field("of", "Out of", Value, ""),
                    ],
                ),
                "",
            ),
        ],
        new: [
            r#"{"title":"Tonight","goals":[{"words":"Find the key","done":"{key found}"},{"words":"Beat the guards","done":"{beaten}","of":5}]}"#,
            r#"{"key found":1,"beaten":2}"#,
        ],
    },
    About {
        kind: Kind::News,
        key: "news",
        name: "News",
        icon: Icon::Bell,
        group: Group::Lists,
        spot: Some(HudSpot::TopRight),
        told: "What the game said a moment ago with add_news, such as who beat whom or what was found",
        fields: &[field(
            "signs",
            "Signs",
            List(
                "sign",
                &[
                    field("kind", "For news of", Text, "What the game calls the kind"),
                    field("sign", "Sign", Sign, ""),
                ],
            ),
            "",
        )],
        new: [
            r#"{"signs":[{"kind":"found","sign":"key"},{"kind":"beaten","sign":"skull"}]}"#,
            "{}",
        ],
    },
    About {
        kind: Kind::Board,
        key: "board",
        name: "Board",
        icon: Icon::List,
        group: Group::Lists,
        spot: Some(HudSpot::TopLeft),
        told: "Who is how far, in a race or a match",
        fields: &[
            field("title", "Title", Text, ""),
            field(
                "lines",
                "Lines",
                List(
                    "line",
                    &[
                        field("name", "Name", Text, ""),
                        field("value", "Shows", Text, ""),
                    ],
                ),
                "",
            ),
            field("chosen", "Bright line", Value, "Which one is the player, from 1"),
        ],
        new: [
            r#"{"title":"Lap {lap} of 3","lines":[{"name":"Vex","value":"first"},{"name":"You","value":"-{behind} m"}],"chosen":2}"#,
            r#"{"lap":1,"behind":14}"#,
        ],
    },
    About {
        kind: Kind::Bag,
        key: "bag",
        name: "Bag",
        icon: Icon::ShoppingBag,
        group: Group::Lists,
        spot: Some(HudSpot::Bottom),
        told: "What someone has with them, in a row or in several",
        fields: &[
            field("name", "Name", Text, "Above it"),
            field("places", "Places", Number([1.0, 48.0, 1.0, 5.0]), ""),
            field("across", "In a row", Number([1.0, 12.0, 1.0, 12.0]), ""),
            field("chosen", "Chosen", Value, "Which place, from 1"),
            field(
                "items",
                "Things",
                List(
                    "thing",
                    &[
                        field("name", "Name", Text, "Shows below when it is chosen"),
                        field("sign", "Sign", Sign, ""),
                        field("picture", "Picture", Picture, "In place of a sign"),
                        field("count", "How many", Value, "At 0 it isn't there. Without it there is one"),
                        field("color", "Colour", Color, "Such as for how rare it is"),
                    ],
                ),
                "",
            ),
        ],
        new: [
            r#"{"places":5,"chosen":1,"items":[{"name":"Sword","sign":"sword"},{"name":"Potion","sign":"potion","count":"{potions}"}]}"#,
            r#"{"potions":3}"#,
        ],
    },
    About {
        kind: Kind::Key,
        key: "key",
        name: "Key",
        icon: Icon::Key,
        group: Group::Lists,
        spot: Some(HudSpot::BottomRight),
        told: "A key or button, and what it does",
        fields: &[
            field("action", "Action", Action, "What the game calls it"),
            field("words", "Words", Text, "What it does here"),
            PLAYER,
        ],
        new: [r#"{"action":"punch","words":"Punch"}"#, "{}"],
    },
    About {
        kind: Kind::Words,
        key: "words",
        name: "Words",
        icon: Icon::Type,
        group: Group::Story,
        spot: Some(HudSpot::Middle),
        told: "Words by themselves",
        fields: &[
            field("words", "Words", Text, ""),
            field("letters", "Letters", Number([10.0, 120.0, 1.0, 24.0]), "How large they are"),
            field("font", "Font", One(&["large", "small"]), "The one for names, or for long texts"),
            field("color", "Colour", Color, ""),
            field("plate", "On a plate", Yes, "On something dark"),
        ],
        new: [r#"{"words":"Old Harrow","letters":36}"#, "{}"],
    },
    About {
        kind: Kind::Picture,
        key: "picture",
        name: "Picture",
        icon: Icon::Image,
        group: Group::Story,
        spot: Some(HudSpot::Middle),
        told: "A picture of your own, such as a logo or a frame",
        fields: &[
            field("picture", "Picture", Picture, "A PNG, JPEG or WebP file"),
            field("wide", "Width", Number([8.0, 1280.0, 4.0, 200.0]), ""),
            field("high", "Height", Number([8.0, 800.0, 4.0, 200.0]), ""),
        ],
        new: ["{}", "{}"],
    },
    About {
        kind: Kind::Letter,
        key: "letter",
        name: "Letter",
        icon: Icon::File,
        group: Group::Story,
        spot: Some(HudSpot::Middle),
        told: "Paper to read",
        fields: &[
            field("title", "Title", Text, ""),
            field("words", "Words", Long, ""),
            field("from", "From", Text, ""),
        ],
        new: [
            r#"{"title":"Dear Mira,","words":"The door under the temple opens for whoever has the key.","from":"Osk","show":"{letter}"}"#,
            r#"{"letter":1}"#,
        ],
    },
    About {
        kind: Kind::Chat,
        key: "chat",
        name: "Phone",
        icon: Icon::MessageCircle,
        group: Group::Story,
        spot: Some(HudSpot::BottomRight),
        told: "Messages on a phone",
        fields: &[
            field("name", "With", Text, ""),
            field("picture", "Face", Picture, ""),
            field(
                "messages",
                "Messages",
                List(
                    "message",
                    &[
                        field("words", "Words", Text, ""),
                        field("mine", "Mine", Yes, "From whoever plays"),
                    ],
                ),
                "",
            ),
            field("count", "How many show", Value, "Without it all do"),
            field("writes", "Writes", Yes, "They are writing another one"),
        ],
        new: [
            r#"{"name":"Sam","messages":[{"words":"are you there yet?"},{"words":"At the pier. It's too quiet","mine":true}],"writes":true}"#,
            "{}",
        ],
    },
    About {
        kind: Kind::Title,
        key: "title",
        name: "Title",
        icon: Icon::Bold,
        group: Group::Story,
        spot: None,
        told: "Large words over a dark screen. The rest makes room for them",
        fields: &[
            field("words", "Words", Text, ""),
            field("above", "Above", Text, ""),
            field("below", "Below", Text, ""),
            field("dark", "How dark", Number([0.0, 1.0, 0.05, 0.8]), ""),
        ],
        new: [
            r#"{"above":"Chapter one","words":"The harbour","show":"{seconds} < 4"}"#,
            "{}",
        ],
    },
    About {
        kind: Kind::Film,
        key: "film",
        name: "Film bars",
        icon: Icon::Camera,
        group: Group::Screen,
        spot: None,
        told: "Dark bars above and below, and nothing else but who speaks",
        fields: &[],
        new: [r#"{"show":"{film}"}"#, "{}"],
    },
    About {
        kind: Kind::Aim,
        key: "aim",
        name: "Crosshair",
        icon: Icon::Plus,
        group: Group::Screen,
        spot: None,
        told: "Something to aim with, in the middle. It says by itself when an enemy is hit",
        fields: &[
            field("shape", "Shape", One(&["cross", "dot", "ring", "scope"]), ""),
            field("far", "Reaches", Number([0.0, 200.0, 1.0, 40.0]), "It is red over an enemy as near as this"),
            field("spread", "Spread", Value, "How wide it is, from 0 to 1"),
            field("fills", "Fills up", Value, "A ring around it, from 0 to 1"),
            field("color", "Colour", Color, ""),
        ],
        new: [r#"{"shape":"cross"}"#, "{}"],
    },
    About {
        kind: Kind::Hits,
        key: "hits",
        name: "Hit numbers",
        icon: Icon::Sparkles,
        group: Group::Screen,
        spot: None,
        told: "Numbers that fly off whoever is hit",
        fields: &[],
        new: ["{}", "{}"],
    },
    About {
        kind: Kind::Danger,
        key: "danger",
        name: "Hit from there",
        icon: Icon::AlertTriangle,
        group: Group::Screen,
        spot: None,
        told: "Which way it came from when a hero is hit",
        fields: &[],
        new: ["{}", "{}"],
    },
    About {
        kind: Kind::Edge,
        key: "edge",
        name: "Bright edges",
        icon: Icon::Square,
        group: Group::Screen,
        spot: None,
        told: "Colour that comes in from the edges, such as for danger",
        fields: &[
            field("color", "Colour", Color, ""),
            field("much", "How much", Value, "From 0 to 1. Without it that is 1"),
        ],
        new: [r#"{"color":"low","much":0.7,"show":"{health} < 0.3"}"#, "{}"],
    },
];

impl Kind {
    pub fn about(self) -> &'static About {
        // Every kind is in it, which a test sees to.
        ALL.iter()
            .find(|about| about.kind == self)
            .unwrap_or(&ALL[0])
    }

    pub fn named(key: &str) -> Option<Self> {
        ALL.iter()
            .find(|about| about.key == key)
            .map(|about| about.kind)
    }

    /// Whether it makes room for itself, so that nothing else can be seen.
    pub fn takes_over(self) -> bool {
        matches!(self, Self::Title | Self::Film)
    }
}

#[cfg(feature = "editor")]
impl About {
    pub fn field(&self, key: &str) -> Option<&'static Field> {
        self.fields.iter().find(|field| field.key == key)
    }
}

/// What the game knows by itself, and what that is.
pub(crate) const KNOWN: [(&str, &str); 19] = [
    (
        "health",
        "of the first player, from 0 to 1. {health 2} is that of the second, and so on",
    ),
    (
        "name",
        "what the first player is called. {name 2} is the second, and so on",
    ),
    ("players", "how many play"),
    ("down", "how many of them are knocked out"),
    ("coins", "how many were taken"),
    ("all coins", "how many there are"),
    ("beaten", "how many enemies were beaten"),
    (
        "all enemies",
        "how many there are, with those that were beaten",
    ),
    ("enemies", "how many are left"),
    ("lives", "how many are left"),
    ("seconds", "how long the game has gone on"),
    ("time", "the same as 1:05"),
    ("level", "which level it is, from 1"),
    ("boss", "what the enemy is called whose health shows"),
    ("boss health", "how much of it is left, from 0 to 1"),
    (
        "aimed at",
        "what the enemy is called in the middle of the view",
    ),
    ("talking", "1 while someone talks and the game waits"),
    ("won", "1 once the game is won"),
    ("lost", "1 once it is lost"),
];
