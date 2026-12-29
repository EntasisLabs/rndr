//! What is shown over a game: coins, enemies, lives, the time, and how it ended.
//!
//! It knows nothing of the editor, so it can be put over any [`Play`]:
//!
//! 1. Keep a [`Hud`], have it [`follow`](Hud::follow) each step, and make it new when
//!    the game starts over.
//! 2. Put its [`view`](Hud::view) after the picture, in the same container.
//! 3. After each update, [`lay_over`] puts it on top of the picture.
//! 4. [`listen`] before anything takes the keys, and [`is_enter`] says whether to play
//!    again.

use std::borrow::Cow;
use std::time::Duration;

use rndr_core::{
    children_of, Absolute, Entity, Input, Label, Layout, LogicalKey, NamedKey, PointerPassThrough,
    Size, TextOverflow, World,
};
use rndr_kit::{view, Style, Token, UiConsumer, View};
use rndr_motion::{Phase, Play, PlayEvent, Question, Score};

use crate::style;

/// How long a note stays, in seconds.
const NOTE: f32 = 2.0;
/// How wide a bar of health is.
const BAR: f32 = 220.0;
/// Text that is read while running.
const BIG: Style = Style::new().size(17.0);
/// What someone says, and how wide it gets.
const SAID: Style = Style::new().size(20.0);
const SPEECH: f32 = 680.0;
const HUGE: Style = Style::new().size(44.0);
/// Behind text, so that it can be read over any picture.
const BACK: Style = Style::new()
    .fill(Token::Navigation)
    .radius(8.0)
    .opacity(0.92);

/// What is shown over a game.
#[derive(Clone, Debug, Default)]
pub struct Hud {
    score: Score,
    /// What to tell for a while, and for how many more seconds.
    note: Option<(Cow<'static, str>, f32)>,
    /// Buttons are called by what is on a gamepad.
    pad: bool,
    /// Large words in the middle, and for how many more seconds.
    banner: Option<(String, f32)>,
    /// Whose health to show, and which part of it is left.
    healths: Vec<(String, f32)>,
    /// Counts of the rules.
    counts: Vec<(String, String)>,
    question: Option<Question>,
    spoken: Option<Words>,
    chosen: usize,
    /// There is another level after this one.
    next: bool,
}

/// What someone says.
#[derive(Clone, Debug)]
struct Words {
    name: String,
    words: String,
    /// The game waits for it.
    holds: bool,
}

impl Hud {
    /// For a game that has just started.
    pub fn new(play: &Play) -> Self {
        Self {
            score: play.score(),
            ..Self::default()
        }
    }

    /// For a game that starts over.
    pub fn again(&self, play: &Play) -> Self {
        Self {
            pad: self.pad,
            next: self.next,
            ..Self::new(play)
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

    /// Show how it is after a step of `passed`.
    pub fn follow(&mut self, play: &Play, passed: Duration) {
        self.score = play.score();
        if let Some((_, left)) = &mut self.note {
            *left -= passed.as_secs_f32();
        }
        self.note = self.note.take().filter(|(_, left)| *left > 0.0);
        for event in play.events() {
            let note = match event {
                PlayEvent::Checkpoint => "Checkpoint",
                PlayEvent::Door => "The door is open",
                _ => continue,
            };
            self.say(note);
        }
        if let Some((_, left)) = &mut self.banner {
            *left -= passed.as_secs_f32();
        }
        self.banner = self.banner.take().filter(|(_, left)| *left > 0.0);
        if let Some(words) = play.bannered() {
            self.banner = Some((words.to_owned(), NOTE));
        }
        let healths = play.healths().into_iter();
        self.healths = healths.map(|(_, name, part)| (name, part)).collect();
        self.counts = play.shown_counts().to_vec();
        self.question = play.question().cloned();
        self.spoken = play.spoken().map(|spoken| Words {
            name: spoken.name.to_owned(),
            words: spoken.words.to_owned(),
            holds: spoken.holds,
        });
        // This may be about one of those.
        if let Some(said) = play.said() {
            self.say(said.to_owned());
        }
    }

    fn say(&mut self, note: impl Into<Cow<'static, str>>) {
        self.note = Some((note.into(), NOTE));
    }

    /// Whether it is won or lost.
    pub fn is_over(&self) -> bool {
        self.score.phase != Phase::Playing
    }

    /// Whether there is nothing to see but who speaks.
    fn is_quiet(&self) -> bool {
        self.spoken.as_ref().is_some_and(|spoken| spoken.holds)
    }

    fn time(&self) -> String {
        let seconds = self.score.seconds as u32;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }

    /// It sends `again` to play again, and `answer` with which one was chosen. Only what
    /// the scene has is shown.
    #[view]
    pub fn view<Action: Clone>(
        &self,
        again: Action,
        answer: impl Fn(usize) -> Action,
    ) -> View<Action> {
        let Score {
            coins,
            all_coins,
            beaten,
            all_enemies,
            ..
        } = self.score;
        Column {
            height: Fill,
            instant: true,
            padding: style::PANEL,
            gap: style::BAR,
            counts: Row {
                gap: style::BAR,
                align: Center,
                coins: if all_coins > 0 && !self.is_quiet() {
                    count("Coins", format!("{coins} of {all_coins}"))
                },
                enemies: if all_enemies > 0 && !self.is_quiet() {
                    count("Beaten", format!("{beaten} of {all_enemies}"))
                },
                lives: if let Some(lives) = self.score.lives.filter(|_| !self.is_quiet()) {
                    count("Lives", lives.to_string())
                },
                time: if self.score.is_game && !self.is_quiet() {
                    count("Time", self.time())
                },
                own: for (name, value) in self.counts.iter().filter(|_| !self.is_quiet()) {
                    Row {
                        key: name.clone(),
                        width: Hug,
                        count: count(name, value.clone()),
                    }
                },
                note: if let Some((note, _)) = &self.note {
                    count(note, String::new())
                },
            },
            healths: Row {
                gap: style::BAR,
                align: Center,
                health: for (at, (name, part)) in
                    self.healths.iter().enumerate().filter(|_| !self.is_quiet())
                {
                    Column {
                        key: at,
                        width: Size::Px(BAR + 2.0 * style::BAR),
                        gap: style::SMALL,
                        padding: style::BAR,
                        style: BACK,
                        name: Text(name.clone(), role = Label, style = BIG),
                        bar: Column {
                            width: Size::Px(BAR),
                            height: 10,
                            style: Style::new().fill(Token::Canvas).radius(5.0),
                            left: if *part > 0.0 {
                                Column {
                                    width: Size::Px((BAR * *part).max(8.0)),
                                    height: 10,
                                    style: Style::new()
                                        .fill(if *part > 0.3 {
                                            Token::HueGreen
                                        } else {
                                            Token::HueRed
                                        })
                                        .radius(5.0),
                                }
                            },
                        },
                    }
                },
            },
            banner: if let Some((words, _)) = self
                .banner
                .as_ref()
                .filter(|_| self.question.is_none() && !self.is_over())
            {
                Column {
                    height: Fill,
                    align: Center,
                    justify: Start,
                    card: Column {
                        width: Hug,
                        padding: style::CARD,
                        style: BACK,
                        words: Text(words.clone(), role = Title, style = HUGE),
                    },
                }
            },
            talk: if let Some(spoken) = self
                .spoken
                .as_ref()
                .filter(|_| self.question.is_none() && !self.is_over())
            {
                Column {
                    height: Fill,
                    align: Center,
                    justify: End,
                    card: Column {
                        width: Size::Px(SPEECH),
                        gap: style::SMALL,
                        padding: style::PANEL,
                        style: BACK,
                        name: Text(spoken.name.clone(), role = Emphasis, style = BIG),
                        words: Text(spoken.words.clone(), style = SAID),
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
                        width: 420,
                        align: Center,
                        gap: style::PANEL,
                        padding: style::CARD,
                        style: BACK,
                        title: Text(question.title.clone(), role = Title, style = HUGE),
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
                        width: Hug,
                        align: Center,
                        gap: style::PANEL,
                        padding: style::CARD,
                        style: BACK,
                        title: Text(
                            if self.score.phase == Phase::Won {
                                "You win"
                            } else {
                                "Game over"
                            },
                            role = Title,
                            style = HUGE,
                        ),
                        time: Text("Time {self.time()}", role = Secondary, style = BIG),
                        again: Button(
                            if self.next && self.score.phase == Phase::Won {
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
}

#[view]
fn count<Action: Clone>(name: &str, value: String) -> View<Action> {
    Row {
        width: Hug,
        gap: style::BAR,
        padding: style::BAR,
        align: Center,
        style: BACK,
        name: Text(name, role = Label, style = BIG),
        value: if !value.is_empty() {
            Text(value, role = Emphasis, style = BIG)
        },
    }
}

/// Take the HUD at `path` out of the layout of a screen, so that it is over what is
/// next to it. Only its buttons get clicks. Call this after the screen has updated
/// and before layout.
pub fn lay_over<Screen: UiConsumer + 'static>(world: &mut World, path: &str) {
    let Some(hud) = rndr_kit::entity::<Screen>(world, path) else {
        return;
    };
    if !world.has::<Absolute>(hud) {
        world.insert(hud, Absolute::fill(0.0));
    }
    let again = format!("{path}/middle/card/again");
    let mut buttons = Vec::from_iter(rndr_kit::entity::<Screen>(world, &again));
    let option = |at: usize| format!("{path}/asks/card/option/{at}");
    buttons.extend((0..).map_while(|at| rndr_kit::entity::<Screen>(world, &option(at))));
    // This one goes on in the next line when it is long.
    let words = rndr_kit::entity::<Screen>(world, &format!("{path}/talk/card/words"));
    let mut all = vec![hud];
    while let Some(entity) = all.pop() {
        if !world.has::<PointerPassThrough>(entity) {
            world.insert(entity, PointerPassThrough);
            // A text fills what it is in, which leaves none when that is only as wide
            // as its text.
            if world.has::<Label>(entity) && Some(entity) != words {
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
                .filter(|part: &Entity| !buttons.contains(part)),
        );
    }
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
