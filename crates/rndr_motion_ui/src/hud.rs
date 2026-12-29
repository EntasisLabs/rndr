//! What is shown over a game: what the game says there is, who talks, questions, and how
//! it ended.
//!
//! It knows nothing of the editor, so it can be put over any [`Play`]:
//!
//! 1. Keep an [`Overlay`], have it [`follow`](Overlay::follow) each step with a [`Hud`],
//!    and start it [`again`](Overlay::again) with the game.
//! 2. Paint its [`painting`](Overlay::painting) over the picture, and put its
//!    [`view`](Overlay::view) after that, in the same container.
//! 3. After each update, [`lay_over`] puts it on top of the picture.
//! 4. [`listen`] before anything takes the keys, and [`is_enter`] says whether to play
//!    again.

pub(crate) mod design;
mod given;
mod live;
mod look;
mod map;
mod parts;
mod pen;
mod picture;
mod plain;
mod scene;
mod shooter;
mod sign;
mod story;
mod things;

use std::time::Duration;

use rndr_core::{
    children_of, text_engine, Absolute, Border, Corners, Entity, Gradient, Input, Label, LabelBox,
    Layout, LogicalKey, NamedKey, PointerPassThrough, Rect, Shadow, Shadows, Size, TextAlign,
    TextOverflow, TextStyle, World,
};
use rndr_kit::{view, Items, Justify, UiConsumer, View};
use rndr_motion::glam::Vec3;
use rndr_motion::{Phase, Play, PlayEvent, Question};

#[cfg(feature = "editor")]
pub use design::look_at_hud;
pub use design::{HudDesign, HudTrouble};
pub use given::{Hud, HudSpot, Mark};
use live::Live;
pub(crate) use look::add_fonts;
pub use look::{HudLook, HudShape};
pub use map::{Compass, MiniMap, Radar};
pub use parts::{
    BossBar, Clock, Combo, Count, Drawn, Goals, HeroCard, HudPart, KeyTip, Meter, Moves, Slot,
};
use parts::{Given, Keys, Part};
use pen::{clear, mix};
pub use picture::Picture;
pub use plain::{HudPicture, HudText};
use scene::Banner;
pub(crate) use scene::Painting;
#[cfg(feature = "editor")]
pub(crate) use scene::{arrange, corner, paint_alone, paint_sign, HudBox, EDGE};
pub use shooter::{Ammo, Crosshair, News};
pub use sign::Sign;
pub use story::{Chat, Letter, Title};
pub use things::{Bag, BagItem, Board, Dial, Rank};

use crate::style::{self, hud::SHADE};
use crate::PlayerAct;

/// How long a note stays, in seconds, and large words.
const NOTE: f32 = 2.0;
const WON: &str = "You win";
const LOST: &str = "Game over";
/// How wide what someone says gets.
const SPEECH: f32 = 680.0;
/// How large that is, who says it, and a question.
const SAID: f32 = 21.0;
const SPEAKER: f32 = 24.0;
const ASKED: f32 = 46.0;
/// And its answers.
const CHOICE: f32 = 23.0;
/// The room around the words of a button.
const BUTTON: [f32; 2] = [20.0, 9.0];

/// What is shown over a game.
#[derive(Clone, Default)]
pub(crate) struct Overlay {
    look: HudLook,
    live: Live,
    /// Views of `rndr_kit` that the game has in it.
    views: Vec<(HudSpot, View<PlayerAct>)>,
    /// What to tell for a while.
    note: Option<Banner>,
    /// Large words in the middle.
    banner: Option<Banner>,
    /// Buttons are called by what is on a gamepad.
    pad: bool,
    question: Option<Question>,
    spoken: Option<Words>,
    chosen: usize,
    /// There is another level after this one.
    next: bool,
    phase: Phase,
    seconds: f32,
    /// How long it has been over, in seconds.
    over: f32,
    /// There is a title, or the bars of a film.
    is_film: bool,
}

/// What someone says.
#[derive(Clone, Debug)]
struct Words {
    name: String,
    words: String,
    /// The game waits for it.
    holds: bool,
}

/// How wide the card of a question has to be for all of its answers.
fn wide(question: &Question) -> f32 {
    let longest = question.options.iter().map(|words| words.chars().count());
    (longest.max().unwrap_or(0) as f32 * 12.0 + 120.0).clamp(420.0, 900.0)
}

/// Go on with large words for `passed`, or start with new ones.
fn go_on(banner: &mut Option<Banner>, passed: f32, new: Option<&str>) {
    if let Some(banner) = banner {
        banner.left -= passed;
        banner.age += passed;
    }
    banner.take_if(|banner| banner.left <= 0.0);
    if let Some(words) = new {
        // A game that says the same in each step has it stay, not come in again and again.
        let stays = |old: &Banner| old.words == words && old.left + passed >= NOTE - 0.001;
        let age = banner.as_ref().filter(|old| stays(old)).map(|old| old.age);
        *banner = Some(Banner {
            words: words.to_owned(),
            left: NOTE,
            age: age.unwrap_or(0.0),
        });
    }
}

impl Overlay {
    /// For a game that has just started, with this look.
    pub fn new(look: HudLook) -> Self {
        Self {
            look,
            ..Self::default()
        }
    }

    /// How it looks now.
    pub fn look(&self) -> &HudLook {
        &self.look
    }

    /// For a game that starts over.
    pub fn again(&self) -> Self {
        Self {
            pad: self.pad,
            next: self.next,
            ..Self::new(self.look.clone())
        }
    }

    /// Say whether another level comes after this one.
    pub fn has_next(&mut self, next: bool) {
        self.next = next;
    }

    /// Say which answer to a question would be given.
    pub fn choose(&mut self, chosen: usize) {
        self.chosen = chosen;
    }

    /// Say whether it is played with a gamepad.
    pub fn by_pad(&mut self, pad: bool) {
        self.pad = pad;
    }

    /// Show `hud` and how the game is, after a step of `passed`.
    pub fn follow(&mut self, mut hud: Hud, play: &Play, passed: Duration, keys: Keys) {
        let seconds = passed.as_secs_f32();
        let events = play.events().iter().rev();
        let note = events.filter_map(|event| match event {
            PlayEvent::Checkpoint => Some("Checkpoint"),
            PlayEvent::Door => Some("The door is open"),
            _ => None,
        });
        // What the game says may be about one of those.
        let note = play.said().or(note.into_iter().next());
        go_on(&mut self.note, seconds, note);
        go_on(&mut self.banner, seconds, play.bannered());
        self.question = play.question().cloned();
        self.spoken = play.spoken().map(|spoken| Words {
            name: spoken.name.to_owned(),
            words: spoken.words.to_owned(),
            holds: spoken.holds,
        });
        let score = play.score();
        (self.phase, self.seconds) = (score.phase, score.seconds);
        self.over = if self.is_over() {
            self.over + seconds
        } else {
            0.0
        };
        self.views.clear();
        hud.parts.retain(|put| match &put.part.given {
            Given::View(view) => {
                self.views.push((put.spot, View::clone(view)));
                false
            }
            _ => true,
        });
        if let Some(look) = hud.look.take() {
            self.look = look;
        }
        self.is_film = hud.cinema || hud.title.is_some();
        let away = self.is_quiet() || self.is_over();
        self.live.follow(hud, play, passed, away, keys);
    }

    /// Whether it is won or lost.
    pub fn is_over(&self) -> bool {
        self.phase != Phase::Playing
    }

    /// Whether there is nothing to see but who speaks.
    fn is_quiet(&self) -> bool {
        self.is_film || self.spoken.as_ref().is_some_and(|spoken| spoken.holds)
    }

    /// The parts that the game has now.
    fn shown(&self) -> impl Iterator<Item = &dyn Part> {
        let parts = self.live.parts.iter().filter(|part| !part.leaves);
        parts.map(|part| &*part.part)
    }

    /// Pictures that have to be there before it is painted.
    fn pictures(&self) -> Vec<Picture> {
        let all = self.live.parts.iter();
        all.flat_map(|part| part.part.pictures()).cloned().collect()
    }

    /// All words in it, as the game gave them.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn words(&self) -> Vec<&str> {
        let banners = self.note.iter().chain(&self.banner);
        let parts = self.shown().flat_map(|part| part.words());
        let title = self.live.titled.iter();
        parts
            .chain(title.flat_map(|titled| titled.title.all_words()))
            .chain(banners.flat_map(|banner| banner.words.lines()))
            .chain([WON, LOST])
            .filter(|words| !words.is_empty())
            .collect()
    }

    /// What it shows, for whoever can't see it.
    pub fn told(&self) -> String {
        let title = self.live.titled.iter().map(|titled| titled.title.told());
        let parts = title.chain(self.shown().map(|part| part.told()));
        let mut all: Vec<String> = parts.filter(|told| !told.is_empty()).collect();
        let banners = self.note.iter().chain(&self.banner);
        all.extend(banners.map(|banner| banner.words.replace('\n', ", ")));
        match self.phase {
            Phase::Playing => {}
            Phase::Won => all.push(WON.into()),
            Phase::Lost => all.push(LOST.into()),
        }
        all.join(". ")
    }

    /// What to paint over the picture of the game now.
    pub fn painting(&self, play: &Play) -> Painting {
        let heroes = play.heroes();
        let has_question = self.question.is_some();
        let is_talking = play.is_talking();
        let over = |id| Some(play.feet_of(id)? + Vec3::Y * play.tall_of(id)? * 1.04);
        let is_busy = is_talking || has_question || self.is_over();
        let several = heroes.len() > 1 && !is_busy && self.banner.is_none();
        let players = heroes.iter().enumerate();
        let names = players.filter(|(_, id)| several && !play.is_down(**id));
        let names = names.filter_map(|(n, id)| Some((over(*id)?, n)));
        // A boss has one elsewhere.
        let elsewhere = play.healths();
        let hurt = play
            .enemies()
            .into_iter()
            .filter(|id| !is_busy && !elsewhere.iter().any(|(of, ..)| of == id));
        let bars = hurt.filter_map(|id| {
            let body = self.live.bodies.get(&id)?;
            let part = [body.health.now, body.health.before].map(|left| left / body.most);
            (part[0] < 0.999).then_some((over(id)?, part))
        });
        let seconds = self.seconds as u32;
        let end = (self.is_over() && !has_question).then(|| {
            let words = if self.phase == Phase::Won { WON } else { LOST };
            let time = format!("{}:{:02}", seconds / 60, seconds % 60);
            (words, time, self.over)
        });
        Painting {
            camera: play.camera(),
            look: self.look.clone(),
            live: self.live.clone(),
            names: names.collect(),
            bars: bars.collect(),
            note: self.note.clone(),
            banner: self
                .banner
                .clone()
                .filter(|_| !has_question && !self.is_over() && !self.is_quiet()),
            end,
            asks: has_question,
            hints: Vec::new(),
        }
    }

    /// It sends `again` to play again, `answer` with which one was chosen, and by way of
    /// `own` what the views of the game send.
    #[view]
    pub fn view<Action: Clone>(
        &self,
        again: Action,
        answer: impl Fn(usize) -> Action,
        own: View<Action>,
    ) -> View<Action> {
        Column {
            height: Fill,
            instant: true,
            own: own,
            talk: if let Some(spoken) = self
                .spoken
                .as_ref()
                .filter(|_| self.question.is_none() && !self.is_over())
            {
                Column {
                    height: Fill,
                    align: Center,
                    justify: End,
                    padding: scene::EDGE,
                    card: Column {
                        width: Size::Px(SPEECH),
                        gap: style::SMALL,
                        padding: style::GROUP,
                        name: Text(spoken.name.clone(), role = Emphasis),
                        words: Text(spoken.words.clone()),
                        hint: if spoken.holds {
                            Text(
                                if self.pad {
                                    "A or Cross to go on"
                                } else {
                                    "Enter to go on"
                                },
                                role = Caption,
                            )
                        },
                    },
                }
            },
            asks: if let Some(question) = &self.question {
                Column {
                    height: Fill,
                    align: Center,
                    justify: Center,
                    card: Column {
                        width: Size::Px(wide(question)),
                        align: Stretch,
                        gap: style::PANEL,
                        padding: style::CARD,
                        title: Text(question.title.clone(), role = Title),
                        option: for (at, words) in question.options.iter().enumerate() {
                            Button(
                                words.clone(),
                                key = at,
                                variant = if at == self.chosen {
                                    Primary
                                } else {
                                    Secondary
                                },
                                on_press = answer(at),
                            )
                        },
                        hint: Text(
                            if self.pad {
                                "Stick to choose, A or Cross to take it"
                            } else {
                                "Arrows to choose, Enter to take it"
                            },
                            role = Caption,
                        ),
                    },
                }
            },
            middle: if self.is_over() && self.question.is_none() {
                Column {
                    height: Fill,
                    align: Center,
                    justify: Center,
                    card: Column {
                        width: 260,
                        align: Stretch,
                        gap: style::PANEL,
                        // Below the large words, which are painted.
                        room: Spacer(size = 290),
                        again: Button(
                            if self.next && self.phase == Phase::Won {
                                "Next level"
                            } else {
                                "Play again"
                            },
                            variant = Primary,
                            on_press = again.clone(),
                        ),
                        hint: Text(
                            if self.pad {
                                "or press Start"
                            } else {
                                "or press Enter"
                            },
                            role = Caption,
                        ),
                    },
                }
            },
        }
    }

    /// The views the game has in its HUD, each where it goes.
    #[view]
    pub fn own_view(&self) -> View<PlayerAct> {
        Column {
            height: Fill,
            instant: true,
            at: for spot in HudSpot::ALL
                .into_iter()
                .filter(|spot| !self.is_quiet() && self.views.iter().any(|(at, _)| at == spot))
            {
                Column {
                    key: spot as usize,
                    height: Fill,
                    padding: scene::EDGE,
                    gap: style::PANEL,
                    align: [Items::Start, Items::Center, Items::End][usize::from(spot.cell()[0])],
                    justify: [Justify::Start, Justify::Center, Justify::End]
                        [usize::from(spot.cell()[1])],
                    before: Spacer(size = 0),
                    each: for (n, (_, view)) in
                        self.views.iter().filter(|(at, _)| *at == spot).enumerate()
                    {
                        Column {
                            key: n,
                            width: Hug,
                            view: view.clone(),
                        }
                    },
                    after: Spacer(size = 0),
                }
            },
        }
    }
}

/// Take the HUD at `path` out of the layout of a screen, so that it is over what is next to
/// it, and have it look the way it should. Only buttons get clicks, and all that a game
/// has in it. Call this after the screen has updated and before layout.
pub(crate) fn lay_over<Screen: UiConsumer + 'static>(
    world: &mut World,
    path: &str,
    shown: impl Fn(&Screen) -> Option<(&Overlay, &Play)>,
) {
    let at = |path: &str| rndr_kit::entity::<Screen>(world, path);
    let Some(hud) = at(path) else {
        return;
    };
    let part = |part: &str| at(&format!("{path}/{part}"));
    let option = |at: usize| part(&format!("asks/card/option/{at}"));
    let mut own = Vec::from_iter((0..).map_while(option));
    own.extend(part("middle/card/again"));
    let buttons = own.clone();
    let sides = ["own", "talk", "asks", "middle"].map(part);
    let cards = ["talk/card", "asks/card"].map(part);
    // These go on in the next line when they are long.
    let words = part("talk/card/words");
    let asked = ["asks/card/title", "asks/card/hint", "middle/card/hint"].map(part);
    let large = [
        (part("talk/card/name"), SPEAKER),
        (part("asks/card/title"), ASKED),
    ];
    let mut spots = Vec::new();
    for spot in HudSpot::ALL {
        let key = spot as usize;
        if let Some(column) = part(&format!("own/at/{key}")) {
            let end = if spot.cell()[1] == 2 {
                "after"
            } else {
                "before"
            };
            spots.push((spot, column, part(&format!("own/at/{key}/{end}"))));
            let views = (0..).map_while(|n| part(&format!("own/at/{key}/each/{n}/view")));
            own.extend(views);
        }
    }
    let look = rndr_kit::screen::<Screen>(world).and_then(&shown);
    let Some(look) = look.map(|(overlay, _)| overlay.look.clone()) else {
        return;
    };
    for side in [Some(hud)].into_iter().chain(sides).flatten() {
        out_of_the_way(world, side);
    }
    let size = world.resource::<rndr_core::Viewport>();
    let size = size.map_or([0.0; 2], |view| [view.width, view.height]);
    for (spot, column, room) in spots {
        out_of_the_way(world, column);
        // What is painted there comes first.
        let shown = rndr_kit::screen::<Screen>(world).and_then(&shown);
        let tall = shown.map(|(overlay, play)| overlay.painting(play).room(world, spot, size));
        let layout = room.and_then(|room| world.get_mut::<Layout>(room));
        if let (Some(layout), Some(tall)) = (layout, tall) {
            layout.height = Size::Px(tall);
        }
    }
    for button in buttons {
        enlarge(world, button, &look);
    }
    for card in cards.into_iter().flatten() {
        dress(world, card, &look);
    }
    let mut all = vec![hud];
    while let Some(entity) = all.pop() {
        if !world.has::<PointerPassThrough>(entity) {
            world.insert(entity, PointerPassThrough);
            // A text fills what it is in, which leaves none when that is only as wide
            // as its text.
            if world.has::<Label>(entity) && Some(entity) != words && !asked.contains(&Some(entity))
            {
                if let Some(layout) = world.get_mut::<Layout>(entity) {
                    layout.width = Size::Hug;
                }
                if let Some(label) = world.get_mut::<Label>(entity) {
                    label.overflow = TextOverflow::Visible;
                }
            }
        }
        let parts = children_of(world, entity);
        all.extend(
            parts
                .into_iter()
                .filter(|part: &Entity| !own.contains(part)),
        );
    }
    for (text, size) in large {
        write_in(world, text, &look.font, size);
    }
    write_in(world, words, &look.small_font, SAID);
    for text in asked.into_iter().flatten() {
        center(world, text);
    }
}

/// Have a button be easy to hit and to read from a sofa, and as wide as what it is in.
fn enlarge(world: &mut World, button: Entity, look: &HudLook) {
    let mut all = vec![button];
    while let Some(entity) = all.pop() {
        if let Some(layout) = world.get_mut::<Layout>(entity) {
            layout.width = Size::Fill;
        }
        let words = world.get::<Label>(entity).map(|label| label.text.clone());
        if let Some(words) = words {
            write_in(world, Some(entity), &look.font, CHOICE);
            let style = world.get::<TextStyle>(entity).cloned().unwrap_or_default();
            let words = text_engine(world).measure(&words, &style, &[], f32::INFINITY);
            let wide = world.get::<Rect>(entity).map_or(0.0, |place| place.w);
            if let Some(label) = world.get_mut::<LabelBox>(entity) {
                // A button has its words at the left otherwise.
                label.inset_x = ((wide - words.width) / 2.0 - 2.0).floor().max(BUTTON[0]);
                label.inset_y = BUTTON[1];
            }
        }
        all.extend(children_of(world, entity));
    }
}

fn center(world: &mut World, text: Entity) {
    // Without one it isn't in the font of the look yet.
    let Some(style) = world.get::<TextStyle>(text).cloned() else {
        return;
    };
    if style.align != TextAlign::Center {
        let align = TextAlign::Center;
        world.insert(text, TextStyle { align, ..style });
    }
}

fn out_of_the_way(world: &mut World, entity: Entity) {
    if !world.has::<Absolute>(entity) {
        world.insert(entity, Absolute::fill(0.0));
    }
}

/// Have what is written in `text` in a font of a look.
fn write_in(world: &mut World, text: Option<Entity>, family: &str, size: f32) {
    let Some(text) = text else {
        return;
    };
    let style = world.get::<TextStyle>(text).cloned().unwrap_or_default();
    if style.family != family || style.size != size {
        let new = TextStyle {
            family: family.into(),
            size,
            weight: 700,
            line_height: Some(1.25),
            ..style
        };
        world.insert(text, new);
    }
}

/// Have a card look like the rest of a HUD.
fn dress(world: &mut World, card: Entity, look: &HudLook) {
    let back = look.back.with_alpha(0.93);
    if world.has::<Shadows>(card) && world.get(card) == Some(&back) {
        return;
    }
    let light = mix(back, look.power[1], 0.16);
    let round = match look.shape {
        HudShape::Slanted => 3.0,
        HudShape::Round => 18.0,
        HudShape::Cut => 6.0,
    };
    world.insert(card, back);
    world.insert(card, Gradient::vertical(light, back));
    world.insert(card, Corners([round; 4]));
    world.insert(
        card,
        Border {
            color: mix(look.edge, look.gold.with_alpha(look.edge.a), 0.5),
            width: 1.5,
        },
    );
    let shade = Shadow::drop(10.0, 36.0, clear(SHADE, 0.55));
    world.insert(card, Shadows(vec![shade]));
}

/// Have all pictures in `overlay` ready to be painted.
pub(crate) fn load_pictures(world: &mut World, overlay: &Overlay) {
    picture::load(world, &overlay.pictures());
}

/// Whether Enter went down in this frame.
#[derive(Default)]
struct Enter(bool);

/// Take in the keys of this frame, before a button gets them.
pub fn listen(world: &mut World) {
    let enter = LogicalKey::Named(NamedKey::Enter);
    let pressed = world.resource::<Input>().is_some_and(|input| {
        let mut keys = input.keys.iter();
        keys.any(|key| key.logical == enter && !key.repeat && !key.released)
    });
    world.insert_local(Enter(pressed));
}

/// Whether Enter was pressed, which plays again when it [is over](Hud::is_over).
pub fn is_enter(world: &World) -> bool {
    world.local::<Enter>().is_some_and(|enter| enter.0)
}
