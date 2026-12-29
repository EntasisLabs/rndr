//! What a HUD is made with: what there is to add on the left, what can be set on the right.

use rndr_core::{Color, Rect, World};
use rndr_kit::{view, PointerEvent, PointerKind, Size, View};
use rndr_paint::{Affine, Canvas as Paper, FillRule, Path, Stroke};
use rndr_ui::{Token, UiTheme};
use serde_json::{Map, Value};

use super::stage::SCREENS;
use super::{small, wrong_show, Does, Home, HudAct, HudMaker, Left, Right, Where};
use crate::editor::{Act, Editor};
use crate::hud::design::{
    is_wrong, read_color, write_color, About, Field, Group, Piece, Takes, ALL, BASES, FONTS, KNOWN,
    READY, SHAPES, SPOTS, TINTS,
};
use crate::hud::{paint_alone, paint_sign, HudLook, Sign};
use crate::{palette, style, VIEWPORT_EFFECT};

/// How wide the panels are, and what is in the right one.
const LEFT: f32 = 264.0;
const RIGHT: f32 = 286.0;
const WIDE: f32 = RIGHT - 2.0 * style::PANEL;
/// How large the picture of a part is, and that of a HUD and of a look.
const CARD: [f32; 2] = [112.0, 64.0];
const READY_CARD: [f32; 2] = [232.0, 145.0];
const LOOK_CARD: [f32; 2] = [126.0, 46.0];
/// Signs beside each other, and how much room each has.
const SIGNS: usize = 7;
const CELL: f32 = 34.0;

/// Actions that every game has.
const ACTIONS: [&str; 7] = ["punch", "block", "jump", "run", "kick", "special", "use"];

const PANEL: rndr_kit::Style = rndr_kit::Style::new().fill(rndr_kit::Token::Navigation);

fn act(does: Does) -> Act {
    Act::Huds(HudAct(does))
}

/// A click on a picture, or nothing.
fn click(event: PointerEvent, does: Does) -> Act {
    act(match event.kind {
        PointerKind::Release => does,
        _ => Does::Nothing,
    })
}

/// The colours that a part can take from the look, by name.
fn named_colors(look: &HudLook) -> Vec<(String, Color)> {
    let plain = TINTS.iter().map(|tint| tint.key.to_owned());
    let plain = plain.filter(|name| !matches!(name.as_str(), "players" | "back" | "edge"));
    let players = (1..=look.players.len()).map(|n| format!("player {n}"));
    let all = plain.chain(players);
    all.filter_map(|name| Some((read_color(&name, look)?, name)))
        .map(|(color, name)| (name, color))
        .collect()
}

impl Editor {
    #[view]
    pub(crate) fn hud_screen(&self, maker: &HudMaker) -> View<Act> {
        let is_scene = matches!(maker.home, Home::Scene);
        let name = match maker.path().and_then(|path| path.file_name()) {
            Some(name) => name.to_string_lossy().into_owned(),
            None if is_scene => format!("The HUD of {}", self.called()),
            None => "A new HUD".to_owned(),
        };
        Column {
            instant: true,
            height: Fill,
            align: Stretch,
            style: Style { fill: Canvas },
            bar: Row {
                gap: style::BAR,
                padding: style::BAR,
                align: Center,
                style: Style { fill: Navigation },
                leave: Button(
                    if maker.is_changed() { "Cancel" } else { "Back" },
                    icon = X,
                    variant = Quiet,
                    on_press = act(Does::Leave),
                ),
                undo: IconButton(
                    Undo2,
                    label = "Undo",
                    enabled = !maker.undo.is_empty() || maker.was.is_some(),
                    on_press = Undo,
                ),
                redo: IconButton(
                    Redo2,
                    label = "Redo",
                    enabled = !maker.redo.is_empty(),
                    on_press = Redo,
                ),
                // However long a message is, the bar stays as it is.
                message: Row {
                    height: 34,
                    align: Center,
                    note: Text(
                        if self.status.is_empty() {
                            name
                        } else {
                            self.status.clone()
                        },
                        role = Label,
                    ),
                },
                right: Row {
                    gap: style::BAR,
                    justify: End,
                    align: Center,
                    open: IconButton(FolderOpen, label = "Open a HUD", on_press = act(Does::Open)),
                    save: IconButton(Save, label = "Save to a file", on_press = act(Does::SaveAs)),
                    play: Button(
                        "Try it",
                        icon = Play,
                        tooltip = "Play with it",
                        on_press = act(Does::Play),
                    ),
                    done: Button(
                        "Done",
                        icon = Check,
                        variant = Primary,
                        on_press = act(Does::Done),
                    ),
                },
            },
            leaving: if maker.leaving {
                Row {
                    gap: style::BAR,
                    padding: style::BAR,
                    align: Center,
                    style: Style { fill: Navigation },
                    ask: Text("Throw away what you changed?", role = Label),
                    stay: Button("Keep it", variant = Primary, on_press = act(Does::Stay)),
                    leave: Button("Throw it away", on_press = act(Does::Leave)),
                }
            },
            middle: Row {
                height: Fill,
                align: Stretch,
                side: self.hud_side(maker),
                center: Column {
                    height: Fill,
                    align: Stretch,
                    stage: Canvas(
                        "The HUD over the game",
                        effect = VIEWPORT_EFFECT,
                        animated = true,
                        draw = maker.shown(),
                        on_pointer = |event| act(Does::Stage(event)),
                    ),
                    below: Row {
                        padding: style::SMALL,
                        justify: Center,
                        style: Style { fill: Content },
                        screens: Segmented(
                            "Screen",
                            options = SCREENS
                                .iter()
                                .enumerate()
                                .map(|(at, (name, _))| (at, *name))
                                .collect::<Vec<_>>(),
                            selected = maker.screen,
                            on_change = |at| act(Does::Screen(at)),
                        ),
                    },
                },
                options: self.hud_options(maker),
            },
        }
    }

    #[view]
    fn hud_side(&self, maker: &HudMaker) -> View<Act> {
        Column {
            width: Size::Px(LEFT),
            height: Fill,
            align: Stretch,
            style: PANEL,
            tabs: Row {
                padding: style::PANEL,
                justify: Center,
                pick: Segmented(
                    "What to add",
                    options = [
                        (Left::Add, "Add"),
                        (Left::Parts, "Parts"),
                        (Left::Start, "Start"),
                    ],
                    selected = maker.left,
                    on_change = |left| act(Does::Left(left)),
                ),
            },
            all: Scroll {
                height: Fill,
                padding: style::PANEL,
                gap: style::GROUP,
                add: if maker.left == Left::Add {
                    self.hud_library(maker)
                },
                parts: if maker.left == Left::Parts {
                    self.hud_parts(maker)
                },
                start: if maker.left == Left::Start {
                    self.hud_starts()
                },
            },
        }
    }

    #[view]
    fn hud_library(&self, maker: &HudMaker) -> View<Act> {
        Column {
            gap: style::WIDE,
            group: for (group, name) in Group::ALL {
                Column {
                    key: name,
                    gap: style::SMALL,
                    title: Text(name, role = Label),
                    rows: for (at, two) in of_group(group).chunks(2).enumerate() {
                        Row {
                            key: at,
                            gap: style::SMALL,
                            card: for (index, about) in two.iter().copied() {
                                Column {
                                    key: about.key,
                                    width: Size::Px(CARD[0]),
                                    one: self.hud_card(maker, index, about),
                                }
                            },
                        }
                    },
                }
            },
        }
    }

    #[view]
    fn hud_card(&self, maker: &HudMaker, index: usize, about: &'static About) -> View<Act> {
        let (cards, kind) = (std::rc::Rc::clone(&maker.cards), about.kind);
        Column {
            width: Size::Px(CARD[0]),
            align: Center,
            gap: style::TIGHT,
            picture: Canvas(
                "Picture of {about.name}",
                width = Size::Px(CARD[0]),
                height = Size::Px(CARD[1]),
                draw = move |world, canvas, size| {
                    style::card(world, canvas, size);
                    let look = &cards.of.look;
                    match &cards.parts[index] {
                        Some(part) => inside(canvas, size, |canvas, size| {
                            paint_alone(part, look, world, canvas, size);
                        }),
                        None => paint_sign(Sign::Icon(about.icon), look, world, canvas, size, 24.0),
                    }
                },
                on_pointer = move |event| click(event, Does::Add(kind)),
            ),
            add: Button(
                about.name,
                variant = Quiet,
                tooltip = about.told,
                on_press = act(Does::Add(kind)),
            ),
        }
    }

    #[view]
    fn hud_parts(&self, maker: &HudMaker) -> View<Act> {
        Column {
            gap: style::TIGHT,
            none: if maker.design.parts.is_empty() {
                Text("There is nothing in it yet", role = Caption)
            },
            part: for piece in &maker.design.parts {
                Button(
                    called(piece),
                    key = piece.id,
                    icon = piece.kind.about().icon,
                    variant = if maker.picked == Some(piece.id) {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = act(Does::Pick(piece.id)),
                )
            },
        }
    }

    #[view]
    fn hud_starts(&self) -> View<Act> {
        Column {
            gap: style::PANEL,
            ready: for (at, ready) in READY.iter().enumerate() {
                Column {
                    key: ready.name,
                    align: Center,
                    gap: style::TIGHT,
                    picture: Canvas(
                        "Picture of {ready.name}",
                        width = Size::Px(READY_CARD[0]),
                        height = Size::Px(READY_CARD[1]),
                        draw = {
                            let paint = small(at);
                            move |world, canvas, size| {
                                style::card(world, canvas, size);
                                paint(world, canvas, size);
                            }
                        },
                        on_pointer = move |event| click(event, Does::Ready(at)),
                    ),
                    begin: Button(ready.name, variant = Quiet, on_press = act(Does::Ready(at))),
                }
            },
        }
    }

    #[view]
    fn hud_options(&self, maker: &HudMaker) -> View<Act> {
        let mut tabs = vec![(Right::Look, "Look"), (Right::Values, "Values")];
        if maker.picked.is_some() {
            tabs.insert(0, (Right::Part, "Part"));
        }
        Column {
            width: Size::Px(RIGHT),
            height: Fill,
            align: Stretch,
            style: PANEL,
            tabs: Row {
                padding: style::PANEL,
                justify: Center,
                pick: Segmented(
                    "What to change",
                    options = tabs,
                    selected = maker.right,
                    on_change = |right| act(Does::Right(right)),
                ),
            },
            all: Scroll {
                height: Fill,
                padding: style::PANEL,
                gap: style::GROUP,
                // What was typed about one isn't for the next one.
                part: for piece in maker
                    .piece()
                    .filter(|_| maker.right == Right::Part)
                    .into_iter()
                {
                    Column {
                        key: piece.id,
                        all: self.hud_piece(maker, piece),
                    }
                },
                look: if maker.right == Right::Look {
                    self.hud_look(maker)
                },
                values: if maker.right == Right::Values {
                    self.hud_values(maker)
                },
            },
        }
    }

    #[view]
    fn hud_piece(&self, maker: &HudMaker, piece: &Piece) -> View<Act> {
        let about = piece.kind.about();
        let whole = |field: &Field| Where {
            item: None,
            key: field.key,
        };
        Column {
            gap: style::GROUP,
            head: Row {
                align: Center,
                gap: style::BAR,
                name: Text(about.name, role = Emphasis),
                rest: Row {
                    justify: End,
                    gap: style::TIGHT,
                    copy: IconButton(CopyPlus, label = "Duplicate", on_press = Duplicate),
                    delete: IconButton(Trash2, label = "Delete", on_press = Delete),
                },
            },
            told: Text(about.told, role = Caption),
            fields: for field in about.fields {
                Column {
                    key: field.key,
                    one: self.hud_field(maker, field, whole(field), &piece.set),
                }
            },
            place: if about.spot.is_some() {
                self.hud_place(piece)
            },
            show: Column {
                gap: style::SMALL,
                name: Row {
                    align: Center,
                    title: Text("Only when", role = Label),
                    rest: Row {
                        justify: End,
                        menu: self.value_menu(maker, |name| Does::Show(format!("{{{name}}}"))),
                    },
                },
                when: TextField(
                    "Only when",
                    width = Size::Px(WIDE),
                    value = piece.show.clone(),
                    placeholder = "Always, or {{coins}} > 3",
                    error = wrong_show(&piece.show),
                    on_change = |show| act(Does::Show(show)),
                    on_submit = |_| act(Does::LetGo),
                ),
            },
        }
    }

    /// Where it is on screen, and how large.
    #[view]
    fn hud_place(&self, piece: &Piece) -> View<Act> {
        Column {
            gap: style::SMALL,
            title: Text("Place", role = Label),
            both: Row {
                gap: style::PANEL,
                align: Center,
                spots: Canvas(
                    "Where it is",
                    width = 96,
                    height = 66,
                    draw = {
                        let at = SPOTS.iter().position(|(_, spot)| *spot == piece.spot);
                        move |world, canvas, size| spots(world, canvas, size, at)
                    },
                    on_pointer = |event| {
                        let cell: [usize; 2] = std::array::from_fn(|way| {
                            let part = event.at[way] / event.size[way].max(1.0);
                            (part * 3.0).clamp(0.0, 2.0) as usize
                        });
                        click(event, Does::Spot(SPOTS[cell[1] * 3 + cell[0]].1))
                    },
                ),
                how: Column {
                    gap: style::SMALL,
                    line: Checkbox(
                        "In line",
                        checked = piece.off.is_none(),
                        on_change = |on| act(Does::InLine(on)),
                    ),
                    behind: Checkbox(
                        "Behind others",
                        checked = piece.behind,
                        on_change = |on| act(Does::Behind(on)),
                    ),
                },
            },
            size: Slider(
                format!("Size {:.0} %", piece.scale * 100.0),
                value = piece.scale,
                min = 0.3,
                max = 3,
                step = 0.05,
                on_change = |to| act(Does::Scale(to as f32)),
                on_release = LetGo,
            ),
        }
    }

    /// One setting. `at` says where it is, and `set` has it.
    fn hud_field(
        &self,
        maker: &HudMaker,
        field: &'static Field,
        at: Where,
        set: &Map<String, Value>,
    ) -> View<Act> {
        let value = set.get(field.key);
        let words = match value {
            Some(Value::String(words)) => words.clone(),
            Some(value) => value.to_string(),
            None => String::new(),
        };
        match field.takes {
            Takes::Text => self.hud_words(maker, field, at, words, None, false),
            Takes::Value => {
                let wrong = value.and_then(|value| is_wrong(field, value));
                self.hud_words(maker, field, at, words, wrong, true)
            }
            Takes::Long => self.hud_long(field, at, words),
            Takes::Number([from, to, by, usual]) => {
                let now = value.and_then(Value::as_f64).unwrap_or(f64::from(usual));
                self.hud_number(field, at, [from, to, by].map(f64::from), now)
            }
            Takes::Yes => self.hud_yes(field, at, value == Some(&Value::Bool(true))),
            Takes::One(all) => self.hud_one(field, at, all, words),
            Takes::Sign => self.hud_sign(field, at, words),
            Takes::Color => self.hud_color(maker, field, at, words),
            Takes::Picture => self.hud_picture(maker, field, at, words),
            Takes::Thing => {
                let things = maker.scene.objects().iter();
                let things = things.filter(|object| object.parent().is_none());
                let mut names: Vec<String> = things.map(|object| object.name.clone()).collect();
                names.sort();
                names.dedup();
                self.hud_name(field, at, names, words)
            }
            Takes::Action => {
                let names = ACTIONS.map(str::to_owned).to_vec();
                self.hud_name(field, at, names, words)
            }
            Takes::List(one, fields) => {
                let all = value.and_then(Value::as_array);
                self.hud_list(maker, field, one, fields, all.map_or(&[], Vec::as_slice))
            }
        }
    }

    #[view]
    fn hud_words(
        &self,
        maker: &HudMaker,
        field: &'static Field,
        at: Where,
        words: String,
        wrong: Option<String>,
        is_value: bool,
    ) -> View<Act> {
        let before = if is_value {
            String::new()
        } else {
            words.clone()
        };
        Column {
            gap: style::SMALL,
            head: Row {
                align: Center,
                name: Text(field.name, role = Label),
                rest: Row {
                    justify: End,
                    menu: self.value_menu(maker, move |name| {
                        Does::Set(at, Some(format!("{before}{{{name}}}").into()))
                    }),
                },
            },
            field: TextField(
                field.name,
                width = Size::Px(wide(at)),
                value = words,
                error = wrong,
                help = field.told,
                on_change = move |words: String| act(Does::Set(at, typed(words, is_value))),
                on_submit = |_| act(Does::LetGo),
            ),
        }
    }

    /// Values of the game to put into a field.
    #[view]
    fn value_menu(&self, maker: &HudMaker, does: impl Fn(&str) -> Does + 'static) -> View<Act> {
        let own = maker.design.needs().into_iter();
        let known = KNOWN.iter().map(|(name, _)| (*name).to_owned());
        let names: Vec<String> = own.chain(known).collect();
        Menu {
            label: "Value",
            tooltip: "Put a value of the game in",
            name: for name in names {
                MenuItem(name.clone(), key = name.clone(), on_pick = act(does(&name)))
            },
        }
    }

    #[view]
    fn hud_long(&self, field: &'static Field, at: Where, words: String) -> View<Act> {
        Column {
            gap: style::SMALL,
            name: Text(field.name, role = Label),
            words: TextArea(
                field.name,
                value = words,
                on_change = move |words: String| act(Does::Set(at, typed(words, false))),
            ),
        }
    }

    #[view]
    fn hud_number(
        &self,
        field: &'static Field,
        at: Where,
        [from, to, by]: [f64; 3],
        now: f64,
    ) -> View<Act> {
        let is_whole = by.fract() == 0.0;
        Column {
            slider: Slider(
                if is_whole {
                    format!("{} {now:.0}", field.name)
                } else {
                    format!("{} {now:.2}", field.name)
                },
                value = now,
                min = from,
                max = to,
                step = by,
                on_change = move |to: f64| {
                    let value = if is_whole {
                        Value::from(to.round() as i64)
                    } else {
                        Value::from((to * 100.0).round() / 100.0)
                    };
                    act(Does::Set(at, Some(value)))
                },
                on_release = LetGo,
            ),
        }
    }

    #[view]
    fn hud_yes(&self, field: &'static Field, at: Where, is: bool) -> View<Act> {
        Checkbox(
            field.name,
            checked = is,
            on_change = move |is: bool| act(Does::Set(at, is.then_some(true.into()))),
        )
    }

    #[view]
    fn hud_one(
        &self,
        field: &'static Field,
        at: Where,
        all: &'static [&'static str],
        now: String,
    ) -> View<Act> {
        let now = all.iter().position(|one| *one == now).unwrap_or(0);
        Column {
            gap: style::SMALL,
            name: Text(field.name, role = Label),
            pick: Segmented(
                field.name,
                options = all
                    .iter()
                    .enumerate()
                    .map(|(n, one)| (n, title(one)))
                    .collect::<Vec<_>>(),
                selected = now,
                on_change = move |n: usize| act(Does::Set(at, (n > 0).then(|| all[n].into()))),
            ),
        }
    }

    #[view]
    fn hud_sign(&self, field: &'static Field, at: Where, now: String) -> View<Act> {
        let picked = Sign::NAMED.iter().position(|(name, _)| *name == now);
        let rows = Sign::NAMED.len().div_ceil(SIGNS);
        Column {
            gap: style::SMALL,
            name: Text(field.name, role = Label),
            signs: Canvas(
                field.name,
                width = Size::Px(SIGNS as f32 * CELL),
                height = Size::Px(rows as f32 * CELL),
                draw = move |world, canvas, _| signs(world, canvas, picked),
                on_pointer = move |event: PointerEvent| {
                    let [x, y] = event.at.map(|way| (way / CELL).max(0.0) as usize);
                    let hit = (x < SIGNS).then_some(y * SIGNS + x);
                    let hit = hit.filter(|hit| *hit < Sign::NAMED.len());
                    match hit {
                        // The one that is there goes away again.
                        Some(hit) => {
                            let new = (picked != Some(hit)).then(|| Sign::NAMED[hit].0.into());
                            click(event, Does::Set(at, new))
                        }
                        None => act(Does::Nothing),
                    }
                },
            ),
        }
    }

    #[view]
    fn hud_color(
        &self,
        maker: &HudMaker,
        field: &'static Field,
        at: Where,
        now: String,
    ) -> View<Act> {
        let look = &maker.design.look.look;
        let named = named_colors(look);
        let colors: Vec<Color> = named.iter().map(|(_, color)| *color).collect();
        let own = read_color(&now, look);
        let picked = named.iter().find(|(name, _)| *name == now);
        let ring = picked.map_or(Color::TRANSPARENT, |(_, color)| *color);
        let names: Vec<String> = named.iter().map(|(name, _)| name.clone()).collect();
        let count = names.len();
        Column {
            gap: style::SMALL,
            name: Text(field.name, role = Label),
            dots: Canvas(
                field.name,
                height = Size::Px(palette::height(count)),
                draw = move |world, canvas, _| palette::draw(world, canvas, &colors, ring),
                on_pointer = move |event: PointerEvent| match palette::at(event.at, count) {
                    Some(hit) => {
                        let new = (names[hit] != now).then(|| names[hit].clone().into());
                        click(event, Does::Set(at, new))
                    }
                    None => act(Does::Nothing),
                },
            ),
            own: Row {
                gap: style::BAR,
                align: Center,
                well: ColorWell(
                    field.name,
                    value = own.unwrap_or(look.ink),
                    on_change = move |color| act(Does::Set(at, Some(write_color(color).into()))),
                    on_commit = |_| act(Does::LetGo),
                ),
                none: if own.is_some() {
                    Button(
                        "Usual",
                        variant = Quiet,
                        on_press = act(Does::Set(at, None)),
                    )
                },
            },
        }
    }

    #[view]
    fn hud_picture(
        &self,
        maker: &HudMaker,
        field: &'static Field,
        at: Where,
        now: String,
    ) -> View<Act> {
        let pictures = maker.design.pictures.iter();
        let mut names: Vec<(String, String)> = pictures
            .map(|pictured| (pictured.name.clone(), pictured.name.clone()))
            .collect();
        names.insert(0, (String::new(), "None".to_owned()));
        let has_some = names.len() > 1;
        Column {
            gap: style::SMALL,
            name: Text(field.name, role = Label),
            pick: Row {
                gap: style::BAR,
                align: Center,
                which: if has_some {
                    Select(
                        field.name,
                        options = names,
                        selected = now,
                        on_change = move |name: String| {
                            act(Does::Set(at, (!name.is_empty()).then(|| name.into())))
                        },
                    )
                },
                file: Button(
                    "Choose a file…",
                    icon = Image,
                    on_press = act(Does::Picture(at)),
                ),
            },
        }
    }

    #[view]
    fn hud_name(
        &self,
        field: &'static Field,
        at: Where,
        names: Vec<String>,
        now: String,
    ) -> View<Act> {
        let mut names = names;
        if !now.is_empty() && !names.contains(&now) {
            names.insert(0, now.clone());
        }
        let options: Vec<(String, String)> = names
            .iter()
            .map(|name| (name.clone(), name.clone()))
            .collect();
        Column {
            gap: style::SMALL,
            name: Text(field.name, role = Label),
            pick: ComboBox(
                field.name,
                options = options,
                selected = now,
                placeholder = field.told,
                width = wide(at),
                on_change = move |name: String| act(Does::Set(at, Some(name.into()))),
                on_submit = move |name: String| act(Does::Set(at, Some(name.into()))),
            ),
        }
    }

    #[view]
    fn hud_list(
        &self,
        maker: &HudMaker,
        field: &'static Field,
        one: &'static str,
        fields: &'static [Field],
        all: &[Value],
    ) -> View<Act> {
        let list = field.key;
        let at = |n: usize, field: &Field| Where {
            item: Some((list, n)),
            key: field.key,
        };
        let sets: Vec<Map<String, Value>> = all
            .iter()
            .map(|one| one.as_object().cloned().unwrap_or_default())
            .collect();
        Column {
            gap: style::BAR,
            name: Text(field.name, role = Label),
            item: for (n, set) in sets.iter().enumerate() {
                Card {
                    key: n,
                    all: Column {
                        gap: style::BAR,
                        head: Row {
                            align: Center,
                            which: Text(format!("{} {}", title(one), n + 1), role = Label),
                            rest: Row {
                                justify: End,
                                gap: style::TIGHT,
                                up: IconButton(
                                    ArrowUp,
                                    label = "Earlier",
                                    enabled = n > 0,
                                    on_press = act(Does::Before(list, n)),
                                ),
                                delete: IconButton(
                                    Trash2,
                                    label = "Remove",
                                    on_press = act(Does::Less(list, n)),
                                ),
                            },
                        },
                        each: for field in fields {
                            Column {
                                key: field.key,
                                one: self.hud_field(maker, field, at(n, field), set),
                            }
                        },
                    },
                }
            },
            more: Button("Add a {one}", icon = Plus, on_press = act(Does::More(list))),
        }
    }

    #[view]
    fn hud_look(&self, maker: &HudMaker) -> View<Act> {
        let dressed = &maker.design.look;
        let look = &dressed.look;
        let shape = SHAPES.iter().position(|(_, shape)| *shape == look.shape);
        let fonts = |now: &String| {
            let mut all: Vec<(String, String)> = FONTS
                .iter()
                .map(|font| ((*font).to_owned(), (*font).to_owned()))
                .collect();
            if !FONTS.contains(&now.as_str()) {
                all.insert(0, (now.clone(), now.clone()));
            }
            all
        };
        let bases: Vec<(usize, &'static str)> =
            BASES.iter().map(|(name, _)| *name).enumerate().collect();
        Column {
            gap: style::GROUP,
            bases: Column {
                gap: style::BAR,
                rows: for (at, two) in bases.chunks(2).enumerate() {
                    Row {
                        key: at,
                        gap: style::BAR,
                        base: for (at, name) in two.iter().copied() {
                            Column {
                                key: name,
                                width: Size::Px(LOOK_CARD[0]),
                                align: Center,
                                gap: style::TIGHT,
                                picture: Canvas(
                                    "Picture of {name}",
                                    width = Size::Px(LOOK_CARD[0]),
                                    height = Size::Px(LOOK_CARD[1]),
                                    draw = {
                                        let cards = std::rc::Rc::clone(&maker.cards);
                                        move |world, canvas, size| {
                                            style::card(world, canvas, size);
                                            let look = BASES[at].1();
                                            if let Some(part) = cards.looks.get(at) {
                                                inside(canvas, size, |canvas, size| {
                                                    paint_alone(part, &look, world, canvas, size);
                                                });
                                            }
                                        }
                                    },
                                    on_pointer = move |event| click(event, Does::Base(at)),
                                ),
                                pick: Button(
                                    title(name),
                                    variant = if dressed.base == name {
                                        Secondary
                                    } else {
                                        Quiet
                                    },
                                    on_press = act(Does::Base(at)),
                                ),
                            }
                        },
                    }
                },
            },
            shape: Column {
                gap: style::SMALL,
                name: Text("Edges", role = Label),
                pick: Segmented(
                    "Edges",
                    options = SHAPES
                        .iter()
                        .enumerate()
                        .map(|(at, (name, _))| (at, title(name)))
                        .collect::<Vec<_>>(),
                    selected = shape,
                    on_change = |at| act(Does::Shape(at)),
                ),
            },
            fonts: Column {
                gap: style::SMALL,
                title: Text("Fonts", role = Label),
                font: Select(
                    "Names",
                    options = fonts(&look.font),
                    selected = look.font.clone(),
                    on_change = |font| act(Does::Font(font)),
                ),
                small_font: Select(
                    "Texts",
                    options = fonts(&look.small_font),
                    selected = look.small_font.clone(),
                    on_change = |font| act(Does::SmallFont(font)),
                ),
                capitals: Checkbox(
                    "Names in capitals",
                    checked = look.capitals,
                    on_change = |on| act(Does::Capitals(on)),
                ),
            },
            colors: Column {
                gap: style::SMALL,
                title: Text("Colours", role = Label),
                tint: for (tint, own) in tints(look) {
                    Column {
                        key: TINTS[tint].key,
                        gap: style::TIGHT,
                        name: Text(TINTS[tint].name, role = Caption),
                        wells: Row {
                            gap: style::SMALL,
                            well: for (at, color) in own.into_iter().enumerate().take(2) {
                                ColorWell(
                                    format!("{} {}", TINTS[tint].name, at + 1),
                                    key = at,
                                    value = color,
                                    on_change = move |color| act(Does::Tint(tint, at, color)),
                                    on_commit = |_| act(Does::LetGo),
                                )
                            },
                        },
                    }
                },
            },
            glow: Slider(
                format!("Glow {:.0} %", look.glow * 100.0),
                value = look.glow,
                max = 1,
                step = 0.05,
                on_change = |to| act(Does::Glow(to as f32)),
                on_release = LetGo,
            ),
            sways: Slider(
                format!("Sways with the camera {:.0} %", look.sways * 100.0),
                value = look.sways,
                max = 1,
                step = 0.05,
                on_change = |to| act(Does::Sways(to as f32)),
                on_release = LetGo,
            ),
        }
    }

    #[view]
    fn hud_values(&self, maker: &HudMaker) -> View<Act> {
        let values = maker.values();
        Column {
            gap: style::PANEL,
            told: Text(
                if values.is_empty() {
                    "Nothing in it shows a value of the game yet"
                } else {
                    "What the game says while you try it"
                },
                role = Caption,
            ),
            value: for (name, tried) in values {
                Column {
                    key: name.clone(),
                    one: self.hud_value(maker, name, tried.map(|worth| worth.to_string())),
                }
            },
        }
    }

    #[view]
    fn hud_value(&self, maker: &HudMaker, name: String, tried: Option<String>) -> View<Act> {
        let number = tried.as_ref().and_then(|tried| tried.parse::<f32>().ok());
        let most = maker.most_of(&name);
        let (typed, slid) = (name.clone(), name.clone());
        Column {
            gap: style::SMALL,
            head: Row {
                align: Center,
                gap: style::BAR,
                title: Text(name.clone(), role = Label),
                rest: Row {
                    justify: End,
                    words: TextField(
                        name.clone(),
                        width = 120,
                        value = tried.unwrap_or_default(),
                        on_change = move |words| act(Does::Try(typed.clone(), words)),
                        on_submit = |_| act(Does::LetGo),
                    ),
                },
            },
            slider: if let Some(number) = number {
                Slider(
                    name,
                    value = number.clamp(0.0, most),
                    max = most,
                    step = if most > 5.0 { 1.0 } else { most / 100.0 },
                    show_label = false,
                    on_change = move |to: f64| act(Does::Try(slid.clone(), format!("{to:.2}"))),
                    on_release = LetGo,
                )
            },
        }
    }
}

impl HudMaker {
    /// How far the slider of a value goes, which stays while it is pulled.
    fn most_of(&self, name: &str) -> f32 {
        let design = self.was.as_ref().map_or(&self.design, |(was, _)| was);
        let mut tries = design.tries.iter();
        let tried = tries.find(|(given, _)| given == name);
        let now = tried.and_then(|(_, value)| value.number()).unwrap_or(0.0);
        let steps = [1.0, 5.0, 10.0, 50.0, 100.0, 500.0, 1000.0, 5000.0];
        steps
            .into_iter()
            .find(|most| now <= *most)
            .unwrap_or(now * 2.0)
    }
}

/// How wide the field of a setting is. A list has a card around each.
fn wide(at: Where) -> f32 {
    if at.item.is_some() {
        SIGNS as f32 * CELL
    } else {
        WIDE
    }
}

/// Those of a group, each with where it is in all of them.
fn of_group(group: Group) -> Vec<(usize, &'static About)> {
    let all = ALL.iter().enumerate();
    all.filter(|(_, about)| about.group == group).collect()
}

/// What a part is called in the list of them.
fn called(piece: &Piece) -> String {
    let about = piece.kind.about();
    let own = ["name", "title", "words", "action", "picture"].into_iter();
    let mut own = own.filter_map(|key| piece.set.get(key)?.as_str());
    match own.find(|words| !words.is_empty()) {
        Some(words) => {
            let short: String = words.chars().take(18).collect();
            format!("{} · {short}", about.name)
        }
        None => match piece.set.get("player").and_then(Value::as_f64) {
            Some(player) => format!("{} {player}", about.name),
            None => about.name.to_owned(),
        },
    }
}

/// With a capital at the start.
fn title(word: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().map(|first| first.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}

/// What was typed. Without anything it is not set, and a plain number is one.
fn typed(words: String, is_value: bool) -> Option<Value> {
    if words.is_empty() {
        return None;
    }
    let number = words.trim().parse::<f64>().ok().filter(|_| is_value);
    let number = number.and_then(serde_json::Number::from_f64);
    // `1.` is on its way to `1.5`.
    let is_done = !words.ends_with(['.', '0']) || !words.contains('.');
    Some(match number.filter(|_| is_done) {
        Some(number) => Value::Number(number),
        None => Value::String(words),
    })
}

/// The colours of a look, each with where it is in [`TINTS`].
fn tints(look: &HudLook) -> Vec<(usize, Vec<Color>)> {
    let mut look = look.clone();
    let all = TINTS.iter().enumerate();
    all.map(|(at, tint)| (at, (tint.of)(&mut look).to_vec()))
        .collect()
}

/// Paint with some room around it.
fn inside(canvas: &mut Paper, size: [f32; 2], paint: impl FnOnce(&mut Paper, [f32; 2])) {
    let room = style::BAR;
    canvas.push_transform(Affine::translate(room, room));
    paint(canvas, size.map(|side| (side - 2.0 * room).max(1.0)));
    canvas.pop_transform();
}

fn signs(world: &World, canvas: &mut Paper, picked: Option<usize>) {
    let look = HudLook::clean();
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    for (at, (_, sign)) in Sign::NAMED.iter().enumerate() {
        let [x, y] = [at % SIGNS, at / SIGNS].map(|n| n as f32 * CELL);
        canvas.push_transform(Affine::translate(x, y));
        if picked == Some(at) {
            let all = Rect {
                x: 1.0,
                y: 1.0,
                w: CELL - 2.0,
                h: CELL - 2.0,
            };
            let ring = Path::round_rect(all, 6.0);
            canvas.stroke(ring, theme.color(Token::Focus), Stroke::solid(2.0));
        }
        paint_sign(*sign, &look, world, canvas, [CELL; 2], 20.0);
        canvas.pop_transform();
    }
}

/// A small screen with its nine places.
fn spots(world: &World, canvas: &mut Paper, size: [f32; 2], picked: Option<usize>) {
    style::card(world, canvas, size);
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    for at in 0..SPOTS.len() {
        let middle = |way: usize, cell: usize| {
            let room = [14.0, 9.0][way];
            size[way] / 2.0 + (cell as f32 - 1.0) * (size[way] / 2.0 - room)
        };
        let [x, y] = [middle(0, at % 3), middle(1, at / 3)];
        let is_it = picked == Some(at);
        let [w, h] = if is_it { [20.0, 9.0] } else { [14.0, 5.0] };
        let token = if is_it {
            Token::Focus
        } else {
            Token::StrongStroke
        };
        let mark = Rect {
            x: x - w / 2.0,
            y: y - h / 2.0,
            w,
            h,
        };
        canvas.fill(
            Path::round_rect(mark, 2.0),
            theme.color(token),
            FillRule::NonZero,
        );
    }
}
