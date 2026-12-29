//! The look in a design: one of the five, and what is different about it.

use rndr_core::Color;
use serde_json::{Map, Value};

use super::super::{HudLook, HudShape};
use super::write::Json;
use super::{meant, Troubles};

type Base = (&'static str, fn() -> HudLook);

/// The five, each with its name in a file.
pub(crate) const BASES: [Base; 5] = [
    ("arcade", HudLook::arcade),
    ("clean", HudLook::clean),
    ("legend", HudLook::legend),
    ("visor", HudLook::visor),
    ("cozy", HudLook::cozy),
];

pub(crate) const SHAPES: [(&str, HudShape); 3] = [
    ("slanted", HudShape::Slanted),
    ("round", HudShape::Round),
    ("cut", HudShape::Cut),
];

/// The fonts that are built in.
#[cfg(feature = "editor")]
pub(crate) const FONTS: [&str; 7] = [
    "Barlow Condensed ExtraBold",
    "Barlow Condensed",
    "Inter",
    "Cinzel",
    "Chakra Petch",
    "Chakra Petch SemiBold",
    "Fredoka Light",
];

/// Colours of a look: what they are called in a file and for people, and where they are.
/// What has two goes from the first one to the second.
#[cfg_attr(
    not(feature = "editor"),
    allow(dead_code, reason = "only the studio tells people")
)]
pub(crate) struct Tint {
    pub key: &'static str,
    pub name: &'static str,
    pub of: fn(&mut HudLook) -> &mut [Color],
}

const fn tint(key: &'static str, name: &'static str, of: fn(&mut HudLook) -> &mut [Color]) -> Tint {
    Tint { key, name, of }
}

pub(crate) const TINTS: [Tint; 11] = [
    tint("health", "Health", |look| &mut look.health),
    tint("low", "Little left", |look| &mut look.low),
    tint("foe", "Enemies", |look| &mut look.foe),
    tint("power", "Power", |look| &mut look.power),
    tint("gold", "Gold", |look| std::slice::from_mut(&mut look.gold)),
    tint("players", "Players", |look| &mut look.players),
    tint("ink", "Words", |look| std::slice::from_mut(&mut look.ink)),
    tint("faint", "Small words", |look| {
        std::slice::from_mut(&mut look.faint)
    }),
    tint("back", "Behind", |look| {
        std::slice::from_mut(&mut look.back)
    }),
    tint("edge", "Edges", |look| std::slice::from_mut(&mut look.edge)),
    tint("lost", "Just lost", |look| {
        std::slice::from_mut(&mut look.lost)
    }),
];

/// `#rrggbb`, or `#rrggbbaa` when it can be seen through.
pub(crate) fn write_color(color: Color) -> String {
    let all = [color.r, color.g, color.b, color.a].map(|c| (c * 255.0).round() as u8);
    let [r, g, b, a] = all;
    let mut text = format!("#{r:02x}{g:02x}{b:02x}");
    if a < 255 {
        text.push_str(&format!("{a:02x}"));
    }
    text
}

fn read_code(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?;
    if !matches!(digits.len(), 6 | 8) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let all = u32::from_str_radix(digits, 16).ok()?;
    let all = if digits.len() == 6 {
        all << 8 | 0xff
    } else {
        all
    };
    let [r, g, b, a] = all.to_be_bytes().map(|c| f32::from(c) / 255.0);
    Some(Color { r, g, b, a })
}

/// A colour of its own, or one of the look, such as `gold` or `player 2`.
pub(crate) fn read_color(text: &str, look: &HudLook) -> Option<Color> {
    if text.starts_with('#') {
        return read_code(text);
    }
    if let Some(player) = text.strip_prefix("player ") {
        let at = player.parse::<usize>().ok()?.checked_sub(1)?;
        return look.players.get(at).copied();
    }
    let tint = TINTS.iter().find(|tint| tint.key == text)?;
    let mut look = look.clone();
    (tint.of)(&mut look).first().copied()
}

/// A look, and which of the five it was made from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Dressed {
    pub base: &'static str,
    pub look: HudLook,
}

impl Default for Dressed {
    fn default() -> Self {
        Self::from_base(0)
    }
}

impl Dressed {
    pub fn from_base(at: usize) -> Self {
        let (base, look) = BASES[at];
        Self { base, look: look() }
    }

    fn untouched(&self) -> HudLook {
        let base = BASES.iter().find(|(name, _)| *name == self.base);
        base.map_or_else(HudLook::arcade, |(_, look)| look())
    }

    pub fn write(&self) -> Json {
        let (look, base) = (&self.look, self.untouched());
        if *look == base {
            return Json::words(self.base);
        }
        let mut all = vec![("base", Json::words(self.base))];
        if look.shape != base.shape {
            let shape = SHAPES.iter().find(|(_, shape)| *shape == look.shape);
            all.extend(shape.map(|(name, _)| ("shape", Json::words(name))));
        }
        for (key, new, old) in [
            ("font", &look.font, &base.font),
            ("small font", &look.small_font, &base.small_font),
        ] {
            if new != old {
                all.push((key, Json::words(new)));
            }
        }
        if look.capitals != base.capitals {
            all.push(("capitals", Json::Raw(look.capitals.to_string())));
        }
        for (key, new, old) in [
            ("glow", look.glow, base.glow),
            ("sways", look.sways, base.sways),
        ] {
            if new != old {
                all.push((key, Json::number(f64::from(new))));
            }
        }
        let (mut look, mut base) = (look.clone(), base);
        for tint in &TINTS {
            let colors = (tint.of)(&mut look);
            if colors != (tint.of)(&mut base) {
                let mut codes = colors.iter().map(|color| Json::words(&write_color(*color)));
                let written = match colors.len() {
                    1 => codes.next().unwrap_or(Json::Array(Vec::new())),
                    _ => Json::Array(codes.collect()),
                };
                all.push((tint.key, written));
            }
        }
        Json::object(all)
    }

    pub fn read(value: &Value, troubles: &mut Troubles) -> Self {
        let named = |name: &str, troubles: &mut Troubles| {
            let at = BASES.iter().position(|(base, _)| *base == name);
            if at.is_none() {
                let all = BASES.map(|(name, _)| name);
                troubles.add(
                    "look",
                    format!("there is no \"{name}\"{}", meant(name, all)),
                );
            }
            Self::from_base(at.unwrap_or(0))
        };
        match value {
            Value::String(name) => named(name, troubles),
            Value::Object(all) => {
                let mut dressed = match all.get("base") {
                    None => Self::default(),
                    Some(Value::String(name)) => named(name, troubles),
                    Some(_) => {
                        troubles.add("look.base", "has to be the name of a look");
                        Self::default()
                    }
                };
                dressed.change(all, troubles);
                dressed
            }
            _ => {
                troubles.add("look", "has to be a name, or { \"base\": a name, ... }");
                Self::default()
            }
        }
    }

    fn change(&mut self, all: &Map<String, Value>, troubles: &mut Troubles) {
        let look = &mut self.look;
        for (key, value) in all {
            let wrong = match (key.as_str(), value) {
                ("base", _) => continue,
                ("shape", Value::String(name)) => {
                    match SHAPES.iter().find(|(shape, _)| shape == name) {
                        Some((_, shape)) => {
                            look.shape = *shape;
                            continue;
                        }
                        None => "is slanted, round or cut".into(),
                    }
                }
                ("shape", _) => "is slanted, round or cut".into(),
                ("font", Value::String(font)) => {
                    look.font.clone_from(font);
                    continue;
                }
                ("small font", Value::String(font)) => {
                    look.small_font.clone_from(font);
                    continue;
                }
                ("font" | "small font", _) => "has to be the name of a font".into(),
                ("capitals", Value::Bool(capitals)) => {
                    look.capitals = *capitals;
                    continue;
                }
                ("capitals", _) => "is true or false".into(),
                ("glow" | "sways", _) => {
                    let much = value.as_f64().filter(|much| (0.0..=1.0).contains(much));
                    match much {
                        Some(much) if key == "glow" => look.glow = much as f32,
                        Some(much) => look.sways = much as f32,
                        None => troubles.add(&format!("look.{key}"), "goes from 0 to 1"),
                    }
                    continue;
                }
                _ => match TINTS.iter().find(|tint| tint.key == key) {
                    Some(tint) => match read_colors(value, (tint.of)(look)) {
                        Ok(()) => continue,
                        Err(wrong) => wrong,
                    },
                    None => {
                        let all = ["shape", "font", "small font", "capitals", "glow", "sways"];
                        let all = all.into_iter().chain(TINTS.iter().map(|tint| tint.key));
                        format!("can't be set{}", meant(key, all))
                    }
                },
            };
            troubles.add(&format!("look.{key}"), wrong);
        }
    }
}

/// Take what is in a file for `colors`. One is enough for several.
fn read_colors(value: &Value, colors: &mut [Color]) -> Result<(), String> {
    let count = colors.len();
    let read = |value: &Value| value.as_str().and_then(read_code);
    let wrong = || {
        if count == 1 {
            "is a colour such as \"#ffcc33\"".to_owned()
        } else {
            format!("is a colour such as \"#ffcc33\", or a list of {count}")
        }
    };
    match value {
        Value::Array(all) if all.len() == count => {
            let new: Option<Vec<Color>> = all.iter().map(read).collect();
            colors.copy_from_slice(&new.ok_or_else(wrong)?);
        }
        _ => colors.fill(read(value).ok_or_else(wrong)?),
    }
    Ok(())
}
