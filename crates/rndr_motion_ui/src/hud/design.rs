//! A HUD as a file: [`HudDesign`]. The HUD maker of the studio works on one, and so can
//! anyone who writes the file.

#[cfg(not(target_arch = "wasm32"))]
mod follow;
mod look;
mod make;
#[cfg(all(test, feature = "editor"))]
mod page;
#[cfg(feature = "editor")]
mod starts;
mod sum;
mod table;
mod write;

use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rndr_motion::Play;
use serde_json::{Map, Value};

use super::parts::SCALES;
use super::{Hud, HudSpot, Picture};
#[cfg(feature = "editor")]
pub(crate) use follow::Followed;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use follow::Live;
pub(crate) use look::Dressed;
#[cfg(feature = "editor")]
pub(crate) use look::{read_color, write_color, BASES, FONTS, SHAPES, TINTS};
#[cfg(feature = "editor")]
pub(crate) use make::Tried;
#[cfg(feature = "editor")]
pub use starts::look_at_hud;
#[cfg(feature = "editor")]
pub(crate) use starts::READY;
pub(crate) use sum::{Sum, Worth};
#[cfg(feature = "editor")]
pub(crate) use table::{About, Group};
pub(crate) use table::{Field, Kind, Takes, ALL, KNOWN};
use write::Json;

/// Where something is, as it is called in a file.
pub(crate) const SPOTS: [(&str, HudSpot); 9] = [
    ("top left", HudSpot::TopLeft),
    ("top", HudSpot::Top),
    ("top right", HudSpot::TopRight),
    ("left", HudSpot::Left),
    ("middle", HudSpot::Middle),
    ("right", HudSpot::Right),
    ("bottom left", HudSpot::BottomLeft),
    ("bottom", HudSpot::Bottom),
    ("bottom right", HudSpot::BottomRight),
];

/// How far off its place something can be.
const FURTHEST: f64 = 4000.0;
/// How many parts there can be.
const MOST: usize = 400;
/// What a picture inside the file starts with.
const DATA: &str = "data:";

/// A HUD that isn't code but a file, `something.hud.json`: which parts there are, where,
/// and what they show. The HUD maker of the studio makes them, and `HUDS.md` says how to
/// write one.
///
/// What a part shows can be a value of the game, such as `{coins}`. The game knows some by
/// itself, and [`Play::show`] and [`Play::set_number`] give it others.
///
/// ```no_run
/// use rndr_motion_ui::{HudDesign, Player};
///
/// Player::open("Coins", "level.json")
///     .each_step(|game| game.set_number("fuel", 80.0))
///     .design(HudDesign::from_json(r#"{
///         "look": "clean",
///         "parts": [
///             { "part": "hero", "at": "top left" },
///             { "part": "count", "at": "top", "sign": "coin", "value": "{coins}" },
///             { "part": "meter", "at": "bottom", "name": "Fuel", "value": "{fuel}", "of": 100 }
///         ]
///     }"#).unwrap())
///     .run();
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HudDesign {
    pub(crate) look: Dressed,
    pub(crate) parts: Vec<Piece>,
    /// What the values are while it is tried out, without a game that gives them.
    pub(crate) tries: Vec<(String, Worth)>,
    pub(crate) pictures: Vec<Pictured>,
    /// The id of the next part.
    next: u32,
}

/// A part of a design.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Piece {
    /// It stays the same for as long as the design is open, and isn't in the file.
    pub id: u32,
    pub kind: Kind,
    pub spot: HudSpot,
    /// How far off it is, when it isn't in line with the others.
    pub off: Option<[f32; 2]>,
    pub scale: f32,
    pub behind: bool,
    /// When it shows. Empty is always.
    pub show: String,
    /// What its [`Field`]s are.
    pub set: Map<String, Value>,
}

/// A picture in a design.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pictured {
    pub name: String,
    pub picture: Picture,
    /// The file it came from, beside that of the design.
    pub file: Option<String>,
}

/// Why something isn't a [`HudDesign`]. It says all that is wrong with it, each in a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudTrouble(Vec<String>);

impl fmt::Display for HudTrouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join("\n"))
    }
}

impl std::error::Error for HudTrouble {}

/// What was found wrong until now.
#[derive(Default)]
pub(crate) struct Troubles(Vec<String>);

impl Troubles {
    fn add(&mut self, place: &str, what: impl fmt::Display) {
        self.0.push(format!("{place}: {what}"));
    }
}

/// What was meant by `word`, to be put after what is wrong with it. When nothing is close,
/// all there is.
fn meant<'a>(word: &str, all: impl IntoIterator<Item = &'a str>) -> String {
    let all: Vec<&str> = all.into_iter().collect();
    let close = all.iter().map(|one| (apart(word, one), one)).min();
    match close {
        Some((far, one)) if far <= 1 + word.chars().count() / 4 => {
            format!(". Did you mean \"{one}\"?")
        }
        _ if all.is_empty() => String::new(),
        _ => format!(". There is {}", all.join(", ")),
    }
}

/// How many letters have to be changed to get from one word to another.
fn apart(one: &str, other: &str) -> usize {
    let other: Vec<char> = other.chars().collect();
    let mut row: Vec<usize> = (0..=other.len()).collect();
    for (y, letter) in one.chars().take(64).enumerate() {
        let mut before = std::mem::replace(&mut row[0], y + 1);
        for (x, same) in other.iter().map(|o| *o == letter).enumerate() {
            let changed = before + usize::from(!same);
            before = row[x + 1];
            row[x + 1] = changed.min(before + 1).min(row[x] + 1);
        }
    }
    row[other.len()]
}

impl HudDesign {
    /// Read one from the text of a file. Pictures have to be inside of it, or be given with
    /// [`picture`](Self::picture) afterwards.
    pub fn from_json(text: &str) -> Result<Self, HudTrouble> {
        Self::read(text, |_| None)
    }

    /// Open a file, with the pictures beside it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: impl AsRef<Path>) -> Result<Self, HudTrouble> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .map_err(|e| HudTrouble(vec![format!("can't be opened: {e}")]))?;
        let folder = path.parent().unwrap_or(Path::new(""));
        Self::read(&text, |file| std::fs::read(folder.join(beside(file)?)).ok())
    }

    /// All of it in a text, with its pictures inside.
    pub fn to_json(&self) -> String {
        self.write(|_| false)
    }

    /// Write it to a file. Pictures that are beside that already aren't in it.
    #[cfg(feature = "editor")]
    pub(crate) fn text_for(&self, path: &Path) -> String {
        let folder = path.parent().unwrap_or(Path::new(""));
        self.write(|pictured| {
            let file = pictured.file.as_deref().and_then(beside);
            let bytes = file.and_then(|file| std::fs::read(folder.join(file)).ok());
            bytes.is_some_and(|bytes| bytes == pictured.picture.bytes())
        })
    }

    /// Give a picture that its parts can show by this name.
    pub fn picture(mut self, name: impl Into<String>, picture: &Picture) -> Self {
        let name = name.into();
        self.pictures.retain(|pictured| pictured.name != name);
        self.pictures.push(Pictured {
            name,
            picture: picture.clone(),
            file: None,
        });
        self
    }

    /// The values it shows that a game has to give it, with [`Play::show`] or
    /// [`Play::set_number`], since it doesn't know them by itself.
    ///
    /// ```
    /// let hud = rndr_motion_ui::HudDesign::from_json(r#"{ "parts": [
    ///     { "part": "count", "at": "top", "value": "{coins} and {gems}" }
    /// ] }"#).unwrap();
    /// assert_eq!(hud.needs(), ["gems"]);
    /// ```
    pub fn needs(&self) -> Vec<String> {
        let mut needs: Vec<String> = Vec::new();
        for name in self.names() {
            if !make::is_known(&name) && !needs.contains(&name) {
                needs.push(name);
            }
        }
        needs
    }

    /// Every value in it, some of them more than once.
    pub(crate) fn names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for piece in &self.parts {
            let show = Sum::read(&piece.show).ok();
            names.extend(show.iter().flat_map(Sum::names).map(str::to_owned));
            names_in(&piece.set, piece.kind.about().fields, &mut names);
        }
        names
    }

    #[cfg(feature = "editor")]
    pub(crate) fn piece(&self, id: u32) -> Option<&Piece> {
        self.parts.iter().find(|piece| piece.id == id)
    }

    pub(crate) fn pictured(&self, name: &str) -> Option<&Picture> {
        let mut all = self.pictures.iter();
        let found = all.find(|pictured| pictured.name == name);
        found.map(|pictured| &pictured.picture)
    }

    /// Add a part. Returns its id.
    pub(crate) fn add(&mut self, piece: Piece) -> u32 {
        let id = self.next;
        self.next += 1;
        self.parts.push(Piece { id, ..piece });
        id
    }

    /// A new part of this kind, and what to try it with.
    #[cfg(feature = "editor")]
    pub(crate) fn new_piece(kind: Kind) -> (Piece, Vec<(String, Worth)>) {
        let about = kind.about();
        let [new, tries] = about.new.map(|text| match serde_json::from_str(text) {
            Ok(Value::Object(all)) => all,
            _ => Map::new(),
        });
        let mut set = new;
        let show = match set.remove("show") {
            Some(Value::String(show)) => show,
            _ => String::new(),
        };
        let piece = Piece {
            id: 0,
            kind,
            spot: about.spot.unwrap_or(HudSpot::Middle),
            off: None,
            scale: 1.0,
            behind: false,
            show,
            set,
        };
        let tries = tries.into_iter();
        let tries = tries.filter_map(|(name, value)| Some((name, worth(&value)?)));
        (piece, tries.collect())
    }

    /// Read `text`. `files` gives what is in the files beside it.
    pub(crate) fn read(
        text: &str,
        files: impl Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Self, HudTrouble> {
        let all: Value =
            serde_json::from_str(text).map_err(|e| HudTrouble(vec![format!("isn't JSON: {e}")]))?;
        let Value::Object(all) = all else {
            return Err(HudTrouble(vec![
                "has to be { \"look\": ..., \"parts\": [...] }".into(),
            ]));
        };
        let mut design = Self::default();
        let mut troubles = Troubles::default();
        for key in all.keys() {
            let known = ["look", "parts", "try", "pictures"];
            if !known.contains(&key.as_str()) {
                troubles.add(key, format!("isn't part of a HUD{}", meant(key, known)));
            }
        }
        if let Some(look) = all.get("look") {
            design.look = Dressed::read(look, &mut troubles);
        }
        match all.get("try") {
            None => {}
            Some(Value::Object(tries)) => {
                for (name, value) in tries {
                    match worth(value) {
                        Some(value) => design.tries.push((name.clone(), value)),
                        None => troubles.add(&format!("try.{name}"), "is a number or a text"),
                    }
                }
            }
            Some(_) => troubles.add("try", "has to be { \"a value\": 3, ... }"),
        }
        match all.get("pictures") {
            None => {}
            Some(Value::Object(pictures)) => {
                for (name, value) in pictures {
                    match read_picture(name, value, &files) {
                        Ok(picture) => design.pictures.push(picture),
                        Err(wrong) => troubles.add(&format!("pictures.{name}"), wrong),
                    }
                }
            }
            Some(_) => troubles.add("pictures", "has to be { \"a name\": \"a file.png\", ... }"),
        }
        match all.get("parts") {
            None => {}
            Some(Value::Array(parts)) if parts.len() <= MOST => {
                for (n, part) in parts.iter().enumerate() {
                    if let Some(piece) = read_piece(n, part, &mut troubles) {
                        design.add(piece);
                    }
                }
            }
            Some(Value::Array(_)) => troubles.add("parts", format!("there can be {MOST}")),
            Some(_) => troubles.add("parts", "has to be a list: [{ \"part\": \"count\", ... }]"),
        }
        if troubles.0.is_empty() {
            Ok(design)
        } else {
            Err(HudTrouble(troubles.0))
        }
    }

    /// Write it. `stays` says which pictures are files beside it.
    fn write(&self, stays: impl Fn(&Pictured) -> bool) -> String {
        let mut all = vec![
            ("look", self.look.write()),
            (
                "parts",
                Json::Array(self.parts.iter().map(Piece::write).collect()),
            ),
        ];
        if !self.tries.is_empty() {
            // By name, as they are read, so that a file stays as it is.
            let mut tries: Vec<_> = self.tries.iter().collect();
            tries.sort_by(|one, other| one.0.cmp(&other.0));
            let tries = tries.into_iter().map(|(name, value)| {
                let value = match value {
                    Worth::Number(number) => Json::number(f64::from(*number)),
                    Worth::Words(words) => Json::words(words),
                };
                (name.as_str(), value)
            });
            all.push(("try", Json::object(tries)));
        }
        if !self.pictures.is_empty() {
            let pictures = self.pictures.iter().map(|pictured| {
                let file = pictured.file.as_deref().filter(|_| stays(pictured));
                let value = file.map_or_else(
                    || {
                        let bytes = STANDARD.encode(pictured.picture.bytes());
                        Json::words(&format!("{DATA};base64,{bytes}"))
                    },
                    Json::words,
                );
                (pictured.name.as_str(), value)
            });
            all.push(("pictures", Json::object(pictures)));
        }
        Json::object(all).file()
    }
}

impl Hud {
    /// Everything in a [`HudDesign`], with how `game` is now. Go on from that with more, such
    /// as a part of your own.
    pub fn design(&mut self, design: &HudDesign, game: &Play) -> &mut Self {
        make::design(self, design, game, None);
        self
    }

    /// The same, to try it out without the game that it is for.
    #[cfg(feature = "editor")]
    pub(crate) fn try_out(&mut self, design: &HudDesign, game: &Play, tried: Tried) {
        make::design(self, design, game, Some(tried));
    }
}

/// `file` when it is beside the design or in a folder there, and not anywhere else.
#[cfg(not(target_arch = "wasm32"))]
fn beside(file: &str) -> Option<&Path> {
    let path = Path::new(file);
    let mut steps = path.components();
    let inside = steps.all(|step| matches!(step, std::path::Component::Normal(_)));
    (inside && !file.is_empty()).then_some(path)
}

fn worth(value: &Value) -> Option<Worth> {
    match value {
        Value::Number(number) => Some(Worth::Number(number.as_f64()? as f32)),
        Value::String(words) => Some(Worth::Words(words.clone())),
        Value::Bool(yes) => Some((*yes).into()),
        _ => None,
    }
}

fn read_picture(
    name: &str,
    value: &Value,
    files: &impl Fn(&str) -> Option<Vec<u8>>,
) -> Result<Pictured, String> {
    let text = value
        .as_str()
        .ok_or("has to be the name of a file beside this one")?;
    let (bytes, file) = if let Some(data) = text.strip_prefix(DATA) {
        let data = data.split_once(',').map_or(data, |(_, data)| data);
        let bytes = STANDARD.decode(data.trim());
        (bytes.map_err(|e| format!("can't be read: {e}"))?, None)
    } else {
        let bytes =
            files(text).ok_or_else(|| format!("there is no \"{text}\" beside this file"))?;
        (bytes, Some(text.to_owned()))
    };
    Ok(Pictured {
        name: name.to_owned(),
        picture: Picture::new(bytes),
        file,
    })
}

fn names_in(set: &Map<String, Value>, fields: &[Field], names: &mut Vec<String>) {
    for field in fields {
        match (field.takes, set.get(field.key)) {
            (Takes::Text | Takes::Long, Some(Value::String(text))) => {
                names.extend(sum::names(text).map(str::to_owned));
            }
            (Takes::Value, Some(Value::String(text))) => {
                let sum = Sum::read(text).ok();
                names.extend(sum.iter().flat_map(Sum::names).map(str::to_owned));
            }
            (Takes::List(_, fields), Some(Value::Array(all))) => {
                for set in all.iter().filter_map(Value::as_object) {
                    names_in(set, fields, names);
                }
            }
            _ => {}
        }
    }
}

impl Piece {
    fn write(&self) -> Json {
        let about = self.kind.about();
        let mut all = vec![("part", Json::words(about.key))];
        if about.spot.is_some() {
            let at = SPOTS.iter().find(|(_, spot)| *spot == self.spot);
            all.extend(at.map(|(name, _)| ("at", Json::words(name))));
            if let Some(off) = self.off {
                let off = off.map(|way| Json::number(f64::from(way)));
                all.push(("off", Json::Array(off.into())));
            }
            if self.scale != 1.0 {
                all.push(("size", Json::number(f64::from(self.scale))));
            }
            if self.behind {
                all.push(("behind", Json::Raw("true".into())));
            }
        }
        all.extend(write_fields(&self.set, about.fields));
        if !self.show.is_empty() {
            all.push(("show", Json::words(&self.show)));
        }
        Json::object(all)
    }
}

fn write_fields(set: &Map<String, Value>, fields: &[Field]) -> Vec<(&'static str, Json)> {
    let written = fields.iter().filter_map(|field| {
        let value = set.get(field.key)?;
        let json = match (field.takes, value) {
            (Takes::List(_, fields), Value::Array(all)) => Json::Array(
                all.iter()
                    .filter_map(Value::as_object)
                    .map(|set| Json::object(write_fields(set, fields)))
                    .collect(),
            ),
            _ => Json::of(value),
        };
        Some((field.key, json))
    });
    written.collect()
}

fn read_piece(n: usize, part: &Value, troubles: &mut Troubles) -> Option<Piece> {
    let place = format!("parts[{n}]");
    let kinds = || ALL.iter().map(|about| about.key);
    let Some(part) = part.as_object() else {
        troubles.add(&place, "has to be { \"part\": \"count\", ... }");
        return None;
    };
    let Some(key) = part.get("part").and_then(Value::as_str) else {
        let all = meant("", kinds());
        troubles.add(&place, format!("has to say which \"part\" it is{all}"));
        return None;
    };
    let Some(kind) = Kind::named(key) else {
        let meant = meant(key, kinds());
        troubles.add(&place, format!("there is no part \"{key}\"{meant}"));
        return None;
    };
    let about = kind.about();
    let place = format!("{place} ({key})");
    let mut piece = Piece {
        id: 0,
        kind,
        spot: about.spot.unwrap_or(HudSpot::Middle),
        off: None,
        scale: 1.0,
        behind: false,
        show: String::new(),
        set: Map::new(),
    };
    let placed: &[&str] = if about.spot.is_some() {
        &["part", "show", "at", "off", "size", "behind"]
    } else {
        &["part", "show"]
    };
    for (key, value) in part {
        if !placed.contains(&key.as_str()) {
            continue;
        }
        let wrong = match (key.as_str(), value) {
            ("show", Value::String(show)) => match Sum::read(show) {
                Ok(_) => {
                    piece.show.clone_from(show);
                    continue;
                }
                Err(wrong) => wrong,
            },
            ("show", Value::Bool(show)) => {
                if !show {
                    piece.show = "0".into();
                }
                continue;
            }
            ("show", _) => "is when it shows, such as \"{coins} > 3\"".to_owned(),
            ("at", Value::String(at)) => match SPOTS.iter().find(|(name, _)| name == at) {
                Some((_, spot)) => {
                    piece.spot = *spot;
                    continue;
                }
                None => format!(
                    "there is no \"{at}\"{}",
                    meant(at, SPOTS.map(|(name, _)| name))
                ),
            },
            ("at", _) => "is a place such as \"top left\"".to_owned(),
            ("off", _) => {
                let ways = value.as_array().and_then(|ways| match &ways[..] {
                    [x, y] => Some([x.as_f64()?, y.as_f64()?]),
                    _ => None,
                });
                match ways.filter(|ways| ways.iter().all(|way| way.abs() <= FURTHEST)) {
                    Some(ways) => {
                        piece.off = Some(ways.map(|way| way as f32));
                        continue;
                    }
                    None => "is [how far right, how far down] in points".to_owned(),
                }
            }
            ("size", _) => {
                let [least, most] = SCALES;
                let size = value.as_f64().map(|size| size as f32);
                match size.filter(|size| (least..=most).contains(size)) {
                    Some(size) => {
                        piece.scale = size;
                        continue;
                    }
                    None => format!("goes from {least} to {most}"),
                }
            }
            ("behind", Value::Bool(behind)) => {
                piece.behind = *behind;
                continue;
            }
            ("behind", _) => "is true or false".to_owned(),
            _ => continue,
        };
        troubles.add(&format!("{place}.{key}"), wrong);
    }
    piece.set = read_fields(&place, part, about.fields, placed, troubles);
    Some(piece)
}

/// What is right in `from`. What isn't one of `fields` or of `others` is a trouble.
fn read_fields(
    place: &str,
    from: &Map<String, Value>,
    fields: &[Field],
    others: &[&str],
    troubles: &mut Troubles,
) -> Map<String, Value> {
    let mut set = Map::new();
    for (key, value) in from {
        if others.contains(&key.as_str()) {
            continue;
        }
        let place = format!("{place}.{key}");
        let Some(field) = fields.iter().find(|field| field.key == key) else {
            let all = fields.iter().map(|field| field.key);
            let meant = meant(key, all.chain(others.iter().copied()));
            troubles.add(&place, format!("can't be set{meant}"));
            continue;
        };
        match (field.takes, value) {
            (Takes::List(one, fields), Value::Array(all)) => {
                let mut read = Vec::new();
                for (n, value) in all.iter().enumerate() {
                    let place = format!("{place}[{n}]");
                    match value.as_object() {
                        Some(value) => {
                            let set = read_fields(&place, value, fields, &[], troubles);
                            read.push(Value::Object(set));
                        }
                        None => troubles.add(&place, format!("has to be a {one} in {{ }}")),
                    }
                }
                set.insert(key.clone(), Value::Array(read));
            }
            _ => match is_wrong(field, value) {
                Some(wrong) => troubles.add(&place, wrong),
                None => {
                    set.insert(key.clone(), value.clone());
                }
            },
        }
    }
    set
}

/// What is wrong with a setting, if anything is.
pub(crate) fn is_wrong(field: &Field, value: &Value) -> Option<String> {
    let text = value.as_str();
    let is_plain = value.is_string() || value.is_number();
    match field.takes {
        Takes::Text | Takes::Long => (!is_plain).then(|| "is a text".into()),
        Takes::Value => match text {
            Some(text) => Sum::read(text).err(),
            None if value.is_number() || value.is_boolean() => None,
            None => Some("is a number, or a value such as \"{coins}\"".into()),
        },
        Takes::Number([from, to, ..]) => {
            let fits = |number: f64| (f64::from(from)..=f64::from(to)).contains(&number);
            let fits = value.as_f64().is_some_and(fits);
            (!fits).then(|| format!("is a number from {from} to {to}"))
        }
        Takes::Yes => (!value.is_boolean()).then(|| "is true or false".into()),
        Takes::One(all) => match text {
            Some(text) if all.contains(&text) => None,
            _ => Some(format!("is one of {}", all.join(", "))),
        },
        Takes::Sign => match text {
            Some(text) if super::Sign::named(text).is_some() => None,
            _ => {
                let all = super::Sign::NAMED.map(|(name, _)| name);
                let meant = meant(text.unwrap_or_default(), all);
                Some(format!("isn't a sign{meant}"))
            }
        },
        Takes::Color => match text {
            Some(text) if look::read_color(text, &super::HudLook::arcade()).is_some() => None,
            _ => {
                Some("is a colour such as \"#ffcc33\", or one of the look such as \"gold\"".into())
            }
        },
        Takes::Picture | Takes::Thing | Takes::Action => text.is_none().then(|| "is a name".into()),
        Takes::List(..) => (!value.is_array()).then(|| "is a list".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrong(text: &str) -> String {
        HudDesign::from_json(text).unwrap_err().to_string()
    }

    /// One of each kind, with everything set that it can have.
    fn full() -> HudDesign {
        fn value(field: &Field) -> Value {
            match field.takes {
                Takes::Text | Takes::Long => "{coins} here".into(),
                Takes::Value => "{coins} / 40".into(),
                Takes::Number([from, to, ..]) => (((from + to) / 2.0) as i64).into(),
                Takes::Yes => true.into(),
                Takes::One(all) => all[all.len() - 1].into(),
                Takes::Sign => "star".into(),
                Takes::Color => "gold".into(),
                Takes::Picture => "face".into(),
                Takes::Thing | Takes::Action => "jump".into(),
                Takes::List(_, fields) => vec![Value::Object(all(fields)); 2].into(),
            }
        }
        fn all(fields: &[Field]) -> Map<String, Value> {
            let all = fields.iter();
            all.map(|field| (field.key.to_owned(), value(field)))
                .collect()
        }
        let face = Picture::new([1, 2, 3]);
        let mut design = HudDesign::default().picture("face", &face);
        for (n, about) in ALL.iter().enumerate() {
            let places = about.spot.is_some();
            design.add(Piece {
                id: 0,
                kind: about.kind,
                spot: about.spot.unwrap_or(HudSpot::Middle),
                off: (places && n % 2 == 0).then_some([12.5, -3.0]),
                scale: if places { 1.5 } else { 1.0 },
                behind: places && n % 3 == 0,
                show: "{coins} >= 0".into(),
                set: all(about.fields),
            });
        }
        design.look.look.gold.r = 0.0;
        design.look.look.players[2].a = 0.2;
        design.tries.push(("coins".into(), Worth::Number(12.0)));
        design
    }

    #[test]
    fn a_design_is_the_same_after_it_was_written() {
        let design = full();
        let text = design.to_json();
        let again = HudDesign::from_json(&text).unwrap();
        // Colours are in steps of 255.
        assert_eq!(again.to_json(), text);
        assert_eq!(again.parts, design.parts);
        assert_eq!(again.tries, design.tries);
        assert_eq!(again.pictures, design.pictures);
        assert_eq!(again.look.look.players[2].a, 0.2);
    }

    #[test]
    fn every_kind_is_in_the_table_and_its_example_is_right() {
        for about in &ALL {
            assert_eq!(about.kind.about().key, about.key);
            assert_eq!(Kind::named(about.key), Some(about.kind));
            let [new, tries] = about.new;
            let new = new.replacen('{', &format!("{{\"part\":\"{}\",", about.key), 1);
            let text = format!("{{\"parts\":[{}],\"try\":{tries}}}", new.replace(",}", "}"));
            let design = HudDesign::from_json(&text).unwrap_or_else(|e| panic!("{text}\n{e}"));
            assert_eq!(design.parts.len(), 1);
        }
        for (name, _) in KNOWN {
            assert!(make::is_known(name), "{name}");
        }
    }

    #[test]
    fn whoever_writes_one_is_told_all_that_is_wrong() {
        let all = wrong(
            r##"{ "look": "arcad", "part": [], "parts": [
                { "part": "cuont" },
                { "part": "count", "colour": "gold", "at": "topleft", "size": 9 },
                { "part": "meter", "value": "{fuel", "sign": "hart", "color": "#12345" },
                { "part": "goals", "goals": [{ "word": "x" }] },
                { "part": "map", "far": 900, "shape": "square" },
                { "part": "title", "at": "top" }
            ] }"##,
        );
        for said in [
            "look: there is no \"arcad\". Did you mean \"arcade\"?",
            "part: isn't part of a HUD. Did you mean \"parts\"?",
            "parts[0]: there is no part \"cuont\". Did you mean \"count\"?",
            "parts[1] (count).at: there is no \"topleft\". Did you mean \"top left\"?",
            "parts[1] (count).size: goes from 0.3 to 4",
            "parts[1] (count).colour: can't be set",
            "parts[2] (meter).value: is missing a \"}\"",
            "parts[2] (meter).sign: isn't a sign. Did you mean \"heart\"?",
            "parts[2] (meter).color: is a colour such as",
            "parts[3] (goals).goals[0].word: can't be set. Did you mean \"words\"?",
            "parts[4] (map).far: is a number from 4 to 80",
            "parts[4] (map).shape: is one of map, radar, large",
            "parts[5] (title).at: can't be set",
        ] {
            assert!(all.contains(said), "{said}\n---\n{all}");
        }
        assert!(wrong("{").contains("line 1"));
        assert!(wrong("[]").contains("has to be"));
        assert!(wrong(r#"{"pictures":{"a":"b.png"}}"#).contains("no \"b.png\""));
    }

    #[cfg(feature = "editor")]
    #[test]
    fn those_to_start_from_are_right_and_are_tried_with_all_they_need() {
        for ready in &READY {
            let design = HudDesign::from_json(ready.text()).unwrap_or_else(|e| panic!("{e}"));
            for name in design.needs() {
                let given = design.tries.iter().any(|(given, _)| *given == name);
                assert!(given, "{}: {name}", ready.name);
            }
            // The names of what is set are right, so writing it loses nothing.
            let again = HudDesign::from_json(&design.to_json()).unwrap();
            assert_eq!(again, design, "{}", ready.name);
        }
    }

    #[test]
    fn a_look_can_change_one_of_the_five() {
        let text = r##"{"look":{"base":"legend","shape":"cut","gold":"#ff8800","health":"#00ff00",
            "back":"#00000080","small font":"Inter","capitals":true,"sways":0.5}}"##;
        let design = HudDesign::from_json(text).unwrap();
        let look = &design.look.look;
        assert_eq!(look.shape, super::super::HudShape::Cut);
        assert_eq!(look::write_color(look.gold), "#ff8800");
        assert_eq!(look.health[0], look.health[1]);
        assert_eq!(look::write_color(look.back), "#00000080");
        assert_eq!(look.font, super::super::HudLook::legend().font);
        assert_eq!(HudDesign::from_json(&design.to_json()).unwrap(), design);
    }

    #[test]
    fn pictures_are_only_read_from_beside_the_file() {
        assert!(beside("face.png").is_some() && beside("faces/teo.png").is_some());
        for file in ["", "/etc/passwd", "../face.png", "a/../../face.png"] {
            assert!(beside(file).is_none(), "{file}");
        }
    }
}
