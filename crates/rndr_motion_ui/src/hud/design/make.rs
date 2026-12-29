//! Making the parts of a [`HudDesign`] with how a game is.

use rndr_core::Color;
use rndr_motion::glam::Vec3;
use rndr_motion::{Phase, Play, PlayEvent};
use serde_json::{Map, Value};

use super::super::*;
use super::sum::{fill, Sum, Worth};
use super::{look, Field, HudDesign, Kind, Takes, KNOWN};

/// How a design is tried out without the game that it is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tried {
    /// It is worked on. The part that is picked shows, no matter what. What covers all others
    /// is only there when it is picked.
    Edited(Option<u32>),
    /// As it would look with what it is tried with.
    #[cfg(feature = "editor")]
    Shown,
    /// In play mode, where what it is tried with is only for what nobody gives it.
    Played,
}

/// What the distance to something in the scene is called: `{to Door}`.
const TO: &str = "to ";

/// Whether every game knows a value by itself.
pub(crate) fn is_known(name: &str) -> bool {
    let (plain, _) = numbered(name);
    name.starts_with(TO) || KNOWN.iter().any(|(known, _)| *known == plain)
}

/// `health 2` as `health` and 1.
fn numbered(name: &str) -> (&str, usize) {
    let parts = name.rsplit_once(' ').and_then(|(plain, number)| {
        let number: usize = number.parse().ok()?;
        matches!(plain, "health" | "name").then_some((plain, number.checked_sub(1)?))
    });
    parts.unwrap_or((name, 0))
}

/// What the game knows by itself.
fn known(game: &Play, name: &str) -> Option<Worth> {
    let number = |number: u32| Some(Worth::Number(number as f32));
    let count = |count: usize| Some(Worth::Number(count as f32));
    let score = game.score();
    if let Some(thing) = name.strip_prefix(TO) {
        let at = game.place_of(game.find(thing.trim())?)?;
        let heroes = game.heroes().into_iter();
        let far = heroes.filter_map(|who| Some(game.place_of(who)?.distance(at)));
        return far.min_by(f32::total_cmp).map(Worth::Number);
    }
    let boss = || {
        let heroes = game.heroes();
        let mut all = game.healths().into_iter();
        all.find(|(who, ..)| !heroes.contains(who))
    };
    let (plain, at) = numbered(name);
    match plain {
        "health" => {
            let who = *game.heroes().get(at)?;
            let most = game.strength(who).map_or(1.0, |strength| strength.health);
            let part = game.health(who) / most.max(f32::MIN_POSITIVE);
            Some(Worth::Number(part.clamp(0.0, 1.0)))
        }
        "name" => {
            let who = *game.heroes().get(at)?;
            Some(Worth::Words(game.name_of(who)?.to_owned()))
        }
        "players" => count(game.heroes().len()),
        "down" => count(
            game.heroes()
                .iter()
                .filter(|who| game.is_down(**who))
                .count(),
        ),
        "coins" => number(score.coins),
        "all coins" => number(score.all_coins),
        "beaten" => number(score.beaten),
        "all enemies" => number(score.all_enemies),
        "enemies" => count(game.enemies().len()),
        "lives" => number(score.lives?),
        "seconds" => Some(Worth::Number(score.seconds)),
        "time" => {
            let seconds = score.seconds as u32;
            let time = format!("{}:{:02}", seconds / 60, seconds % 60);
            Some(Worth::Words(time))
        }
        "level" => count(game.level() + 1),
        "boss" => Some(Worth::Words(boss()?.1)),
        "boss health" => Some(Worth::Number(boss()?.2)),
        "aimed at" => {
            let who = game.aimed_at(100.0)?;
            Some(Worth::Words(game.name_of(who)?.to_owned()))
        }
        "talking" => Some(game.is_talking().into()),
        "won" => Some((score.phase == Phase::Won).into()),
        "lost" => Some((score.phase == Phase::Lost).into()),
        _ => None,
    }
}

/// What there is to see in the place of what isn't there while a design is tried out.
fn stand_in(name: &str) -> Option<Worth> {
    let (plain, at) = numbered(name);
    Some(match plain {
        "health" => Worth::Number([0.85, 0.6, 0.4, 0.95][at % 4]),
        "name" => Worth::Words(format!("Player {}", at + 1)),
        "lives" => Worth::Number(3.0),
        "boss" => Worth::Words("The boss".into()),
        "boss health" => Worth::Number(0.7),
        _ => return None,
    })
}

/// What a value is now.
fn value(design: &HudDesign, game: &Play, tried: Option<Tried>, name: &str) -> Option<Worth> {
    let of_game = || of_game(game, name);
    let given = || {
        let mut tries = design.tries.iter();
        tries
            .find(|(given, _)| given == name)
            .map(|(_, value)| value.clone())
    };
    match tried {
        None => of_game(),
        Some(Tried::Played) => of_game().or_else(given),
        Some(_) => given().or_else(of_game).or_else(|| stand_in(name)),
    }
}

/// What a game gave, or what it knows by itself.
fn of_game(game: &Play, name: &str) -> Option<Worth> {
    let shown = game.shown_counts().iter().find(|(shown, _)| shown == name);
    if let Some((_, words)) = shown {
        return Some(Worth::Words(words.clone()));
    }
    let given = game.numbers().find(|(given, _)| *given == name);
    if let Some((_, number)) = given {
        return Some(Worth::Number(number));
    }
    known(game, name)
}

/// What is set about a part, or about one of the things in it.
struct Told<'a> {
    set: &'a Map<String, Value>,
    fields: &'static [Field],
    all: &'a All<'a>,
}

/// What all parts are made with.
struct All<'a> {
    design: &'a HudDesign,
    game: &'a Play,
    tried: Option<Tried>,
}

impl All<'_> {
    fn value(&self, name: &str) -> Option<Worth> {
        value(self.design, self.game, self.tried, name)
    }

    /// Whether there is something in the place of what the game doesn't have.
    fn stands_in(&self) -> bool {
        self.tried.is_some_and(|tried| tried != Tried::Played)
    }
}

impl Told<'_> {
    fn get(&self, key: &str) -> Option<&Value> {
        debug_assert!(self.fields.iter().any(|field| field.key == key), "{key}");
        self.set.get(key)
    }

    /// The words, with the values in them.
    fn words(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::String(text)) => fill(text, &|name| self.all.value(name)),
            Some(value) => value.to_string(),
            None => String::new(),
        }
    }

    /// The same, or nothing when there are none.
    fn some_words(&self, key: &str) -> Option<String> {
        Some(self.words(key)).filter(|words| !words.is_empty())
    }

    fn value(&self, key: &str) -> Option<f32> {
        let number = match self.get(key)? {
            Value::String(text) => {
                let sum = Sum::read(text).ok()?;
                sum.work_out(&|name| self.all.value(name))?.number()?
            }
            Value::Bool(yes) => f32::from(u8::from(*yes)),
            value => value.as_f64()? as f32,
        };
        Some(number).filter(|number| number.is_finite())
    }

    /// The same, as a count.
    fn count(&self, key: &str) -> Option<u32> {
        self.value(key).map(|value| value.round().max(0.0) as u32)
    }

    /// How much there is, from 0 to 1, when it is full at what `of` says.
    fn part(&self, key: &str) -> f32 {
        let of = self.value("of").unwrap_or(1.0);
        self.value(key).unwrap_or(0.0) / of.max(f32::MIN_POSITIVE)
    }

    /// A number that is always there.
    fn number(&self, key: &str) -> f32 {
        let given = self.get(key).and_then(Value::as_f64);
        let usual = self.fields.iter().find(|field| field.key == key);
        let usual = usual.map(|field| match field.takes {
            Takes::Number([.., usual]) => usual,
            _ => 0.0,
        });
        given.map_or_else(|| usual.unwrap_or(0.0), |given| given as f32)
    }

    /// Which player it is about, from 0.
    fn player(&self) -> usize {
        (self.number("player") as usize).saturating_sub(1)
    }

    fn yes(&self, key: &str) -> bool {
        self.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    fn one(&self, key: &str) -> &str {
        self.get(key).and_then(Value::as_str).unwrap_or_default()
    }

    fn sign(&self, key: &str) -> Option<Sign> {
        Sign::named(self.one(key))
    }

    fn color(&self, key: &str) -> Option<Color> {
        look::read_color(self.one(key), &self.all.design.look.look)
    }

    fn picture(&self, key: &str) -> Option<&Picture> {
        self.all.design.pictured(self.one(key))
    }

    /// Each of a list.
    fn each(&self, key: &str) -> impl Iterator<Item = Told<'_>> {
        let fields = self.fields.iter().find(|field| field.key == key);
        let fields = match fields.map(|field| field.takes) {
            Some(Takes::List(_, fields)) => fields,
            _ => &[],
        };
        let all = self.get(key).and_then(Value::as_array);
        let all = all.into_iter().flatten().filter_map(Value::as_object);
        all.map(move |set| Told {
            set,
            fields,
            all: self.all,
        })
    }

    /// Where the things in the scene are that a list of places is about.
    fn places(&self) -> Vec<(Sign, Option<Color>, Vec3)> {
        let mut all = Vec::new();
        for place in self.each("places") {
            let sign = place.sign("sign").unwrap_or(Sign::Flag);
            for at in place.things("thing") {
                all.push((sign, place.color("color"), at));
            }
        }
        all
    }

    fn things(&self, key: &str) -> Vec<Vec3> {
        let game = self.all.game;
        let all = game.find_all(self.one(key)).into_iter();
        all.filter_map(|id| game.place_of(id)).collect()
    }
}

/// Have all of `design` in `hud`.
pub(super) fn design(hud: &mut Hud, design: &HudDesign, game: &Play, tried: Option<Tried>) {
    hud.look(design.look.look.clone());
    let all = All {
        design,
        game,
        tried,
    };
    for piece in &design.parts {
        let is_picked = tried == Some(Tried::Edited(Some(piece.id)));
        if piece.kind.takes_over() && matches!(tried, Some(Tried::Edited(_))) && !is_picked {
            continue;
        }
        let shows = piece.show.is_empty()
            || Sum::read(&piece.show).is_ok_and(|sum| sum.is_yes(&|name| all.value(name)));
        if !shows && !is_picked {
            continue;
        }
        let told = Told {
            set: &piece.set,
            fields: piece.kind.about().fields,
            all: &all,
        };
        if let Some(part) = told.make(piece.kind, hud) {
            let mut part = part.scaled(piece.scale);
            part.behind = piece.behind;
            hud.parts.push(given::Put {
                spot: piece.spot,
                part,
                off: piece.off,
                id: Some(piece.id),
            });
        }
    }
}

impl Told<'_> {
    /// The part, or `None` when there is none now or when it is about all of the screen.
    fn make(&self, kind: Kind, hud: &mut Hud) -> Option<HudPart> {
        Some(match kind {
            Kind::Hero => self.hero()?.into(),
            Kind::Boss => {
                let health = self.all.value("boss health")?.number()?;
                let name = self.some_words("name");
                let name = name.or_else(|| Some(self.all.value("boss")?.to_string()));
                BossBar::new(name.unwrap_or_default())
                    .title(self.words("title"))
                    .health(health)
                    .parts(self.number("parts") as u32)
                    .into()
            }
            Kind::Moves => self.moves()?.into(),
            Kind::Combo => {
                let combo = Combo::new(self.count("hits")?);
                let combo = match self.value("left") {
                    Some(left) => combo.left(left),
                    None => combo,
                };
                match self.some_words("cheers") {
                    Some(cheers) => combo.cheers(cheers),
                    None => combo,
                }
                .into()
            }
            Kind::Ammo => {
                let now = self.count("now").unwrap_or(0);
                let mut ammo = Ammo::new(now, self.count("of").unwrap_or(now));
                if let Some(spare) = self.count("spare") {
                    ammo = ammo.spare(spare);
                }
                if let Some(loads) = self.value("loads").filter(|part| *part > 0.0) {
                    if loads < 1.0 {
                        ammo = ammo.loads(loads);
                    }
                }
                ammo.name(self.words("name")).into()
            }
            Kind::Count => {
                let count = Count::named(self.words("name"), self.words("value"));
                match self.sign("sign") {
                    Some(sign) => count.sign(sign),
                    None => count,
                }
                .into()
            }
            Kind::Meter => {
                let mut meter = Meter::new(self.words("name"), self.part("value"));
                if let Some(sign) = self.sign("sign") {
                    meter = meter.sign(sign);
                }
                if let Some(color) = self.color("color") {
                    meter = meter.color(color);
                }
                meter.into()
            }
            Kind::Clock => {
                let left = self.value("seconds")?.max(0.0);
                Clock::new(left).name(self.words("name")).into()
            }
            Kind::Rank => Rank::new(self.count("level").unwrap_or(0), self.part("value"))
                .name(self.words("name"))
                .into(),
            Kind::Dial => {
                let most = self.value("of").unwrap_or(100.0).max(1.0);
                let dial = Dial::new(self.value("value").unwrap_or(0.0), most);
                let dial = dial.unit(self.words("unit")).gear(self.words("gear"));
                match self.number("hot") {
                    hot if hot < 1.0 => dial.hot(hot),
                    _ => dial,
                }
                .into()
            }
            Kind::Map => self.map(),
            Kind::Compass => {
                let places = self.places().into_iter();
                let compass = Compass::of(self.all.game);
                places
                    .fold(compass, |compass, (sign, color, at)| match color {
                        Some(color) => compass.colored(sign, at, color),
                        None => compass.sign(sign, at),
                    })
                    .into()
            }
            Kind::Goals => {
                let goals = Goals::new(self.words("title"));
                let each = self.each("goals");
                each.fold(goals, |goals, goal| {
                    let (words, done) = (goal.words("words"), goal.count("done").unwrap_or(0));
                    match goal.count("of") {
                        Some(of) => goals.count(words, done, of),
                        None => goals.goal(words, done > 0),
                    }
                })
                .into()
            }
            Kind::News => {
                let news = News::of(self.all.game);
                let each = self.each("signs");
                each.fold(news, |news, one| match one.sign("sign") {
                    Some(sign) => news.sign(one.words("kind"), sign),
                    None => news,
                })
                .into()
            }
            Kind::Board => {
                let board = Board::new(self.words("title"));
                let lines = self.each("lines");
                let board = lines.fold(board, |board, line| {
                    board.line(line.words("name"), line.words("value"))
                });
                match self.count("chosen") {
                    Some(line @ 1..) => board.chosen(line as usize - 1),
                    _ => board,
                }
                .into()
            }
            Kind::Bag => self.bag(),
            Kind::Key => KeyTip::new(self.one("action"), self.words("words"))
                .player(self.player())
                .into(),
            Kind::Words => {
                let mut words = HudText::new(self.words("words")).size(self.number("letters"));
                if self.one("font") == "small" {
                    words = words.small_font();
                }
                if let Some(color) = self.color("color") {
                    words = words.color(color);
                }
                if self.yes("plate") {
                    words = words.plate();
                }
                words.into()
            }
            Kind::Picture => {
                let size = [self.number("wide"), self.number("high")];
                HudPicture::new(self.picture("picture")?, size).into()
            }
            Kind::Letter => Letter::new(self.words("title"), self.words("words"))
                .from(self.words("from"))
                .into(),
            Kind::Chat => self.chat(),
            Kind::Mark => {
                for at in self.things("thing") {
                    let mark = Mark::new(self.sign("sign").unwrap_or(Sign::Flag));
                    let mut mark = mark.words(self.words("words"));
                    mark.color = self.color("color");
                    mark.is_near = self.yes("near");
                    hud.mark(at, mark);
                }
                return None;
            }
            Kind::Title => {
                let title = Title::new(self.words("words")).above(self.words("above"));
                let title = title.below(self.words("below"));
                hud.title(title.dark(self.number("dark")));
                return None;
            }
            Kind::Film => {
                hud.cinema();
                return None;
            }
            Kind::Aim => {
                hud.aim(self.aim());
                return None;
            }
            Kind::Hits => {
                hud.hits();
                return None;
            }
            Kind::Danger => {
                self.danger(hud);
                return None;
            }
            Kind::Edge => {
                let color = self
                    .color("color")
                    .unwrap_or(self.all.design.look.look.low[0]);
                hud.edge(color, self.value("much").unwrap_or(1.0));
                return None;
            }
        })
    }

    fn hero(&self) -> Option<HeroCard> {
        let (game, at) = (self.all.game, self.player());
        let mut card = match game.heroes().get(at) {
            Some(who) => HeroCard::of(game, *who),
            None if self.all.stands_in() => HeroCard::new("").color(*self.look_player(at)?),
            None => return None,
        };
        let given = |plain: &str| match at {
            0 => self.all.value(plain),
            _ => self.all.value(&format!("{plain} {}", at + 1)),
        };
        if self.all.stands_in() {
            // It can be tried with others than those that are there.
            let health = given("health").and_then(|health| health.number());
            card = card.health(health.unwrap_or(1.0));
        }
        let name = self.some_words("name");
        if let Some(name) = name.or_else(|| Some(given("name")?.to_string())) {
            card = card.name(name);
        }
        if let Some(picture) = self.picture("picture") {
            card = card.picture(picture);
        } else if let Some(sign) = self.sign("sign") {
            card = card.sign(sign);
        }
        if let Some(power) = self.value("power") {
            card = card.power(power);
        }
        if let Some(lives) = self.count("lives") {
            card = card.lives(lives);
        }
        if let Some(color) = self.color("color") {
            card = card.color(color);
        }
        for badge in self.each("badges") {
            let left = badge.value("left").unwrap_or(1.0);
            if let Some(sign) = badge.sign("sign").filter(|_| left > 0.0) {
                card = card.badge(sign, left);
            }
        }
        Some(card)
    }

    fn look_player(&self, at: usize) -> Option<&Color> {
        self.all.design.look.look.players.get(at)
    }

    fn moves(&self) -> Option<Moves> {
        let player = self.player();
        if !self.all.stands_in() && player >= self.all.game.heroes().len() {
            return None;
        }
        let moves = self.each("moves").map(|one| {
            let sign = one.sign("sign").unwrap_or(Sign::Fist);
            let mut slot = Slot::new(sign, one.one("action"));
            if let Some(waits) = one.value("waits").filter(|waits| *waits > 0.0) {
                slot = slot.waits(waits, one.value("of").unwrap_or(waits));
            }
            if let Some(full) = one.value("full") {
                slot = slot.full(full);
            }
            if let Some(left) = one.count("left") {
                slot = slot.left(left);
            }
            slot
        });
        Some(moves.fold(Moves::new(player), Moves::slot))
    }

    fn map(&self) -> HudPart {
        let (game, far) = (self.all.game, self.number("far"));
        let places = self.places().into_iter();
        if self.one("shape") == "radar" {
            let radar = Radar::around(game, far);
            return places
                .fold(radar, |radar, (sign, color, at)| match color {
                    Some(color) => radar.colored(sign, at, color),
                    None => radar.sign(sign, at),
                })
                .into();
        }
        let mut map = MiniMap::around(game, far).name(self.words("name"));
        if self.yes("north") {
            map = map.north_up();
        }
        if self.one("shape") == "large" {
            map = map.large();
        }
        places
            .fold(map, |map, (sign, color, at)| match color {
                Some(color) => map.colored(sign, at, color),
                None => map.sign(sign, at),
            })
            .into()
    }

    fn bag(&self) -> HudPart {
        let bag = Bag::new(self.number("places") as usize)
            .across(self.number("across") as usize)
            .name(self.words("name"));
        let bag = self.each("items").fold(bag, |bag, item| {
            let count = item.count("count");
            if count == Some(0) {
                return bag;
            }
            let name = item.words("name");
            let mut thing = match item.picture("picture") {
                Some(picture) => BagItem::pictured(name, picture),
                None => BagItem::new(name, item.sign("sign").unwrap_or(Sign::Star)),
            };
            if let Some(count) = count {
                thing = thing.count(count);
            }
            if let Some(color) = item.color("color") {
                thing = thing.color(color);
            }
            bag.item(thing)
        });
        match self.count("chosen") {
            Some(place @ 1..) => bag.chosen(place as usize - 1),
            _ => bag,
        }
        .into()
    }

    fn chat(&self) -> HudPart {
        let mut chat = Chat::new(self.words("name"));
        if let Some(picture) = self.picture("picture") {
            chat = chat.picture(picture);
        }
        let most = self
            .count("count")
            .map_or(usize::MAX, |count| count as usize);
        for message in self.each("messages").take(most) {
            let words = message.words("words");
            chat = if message.yes("mine") {
                chat.mine(words)
            } else {
                chat.theirs(words)
            };
        }
        if self.yes("writes") {
            chat = chat.types();
        }
        chat.into()
    }

    fn aim(&self) -> Crosshair {
        let aim = match self.one("shape") {
            "dot" => Crosshair::dot(),
            "ring" => Crosshair::ring(),
            "scope" => Crosshair::scope(),
            _ => Crosshair::cross(),
        };
        let far = self.number("far");
        let on = far > 0.0 && self.all.game.aimed_at(far).is_some();
        let mut aim = aim.spread(self.value("spread").unwrap_or(0.1)).on(on);
        if let Some(fills) = self.value("fills") {
            aim = aim.fills(fills);
        }
        if let Some(color) = self.color("color") {
            aim = aim.color(color);
        }
        aim
    }

    /// The enemy who is nearest is who did it.
    fn danger(&self, hud: &mut Hud) {
        let game = self.all.game;
        let heroes = game.heroes();
        let hit = game.happened().iter().filter(|one| {
            let hits = matches!(one.event, PlayEvent::Hurt | PlayEvent::Hit);
            hits && one.who.is_some_and(|who| heroes.contains(&who))
        });
        for one in hit {
            let enemies = game.enemies().into_iter();
            let places = enemies.filter_map(|enemy| game.place_of(enemy));
            let near = |place: &Vec3| place.distance_squared(one.at);
            if let Some(from) = places.min_by(|a, b| near(a).total_cmp(&near(b))) {
                hud.danger(from);
            }
        }
    }
}
