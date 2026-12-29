//! The screen where someone is made: what there is at the left, them in the middle, and
//! what is picked at the right.

use rndr_character::{sliders, Beard, Cut, Hair, Paint, Slider, Style};
use rndr_core::{Color, Size};
use rndr_kit::{view, View};

use super::{PersonAct, PersonNumber, PersonPart, PersonPicture, PersonTab, Someone, NEAR, RADIUS};
use crate::editor::{Act, Editor};
use crate::{overlay, style, VIEWPORT_EFFECT};

const fn rgb(all: u32) -> Color {
    let [_, r, g, b] = all.to_be_bytes();
    Color {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
}

/// Colours to begin with, for each kind of thing.
pub(super) const SKIN: [Color; 8] = [
    rgb(0xf6d7c3),
    rgb(0xe8bfa0),
    rgb(0xd9a583),
    rgb(0xc68e68),
    rgb(0xa97250),
    rgb(0x87563a),
    rgb(0x643e2b),
    rgb(0x452a1f),
];
pub(super) const HAIR: [Color; 8] = [
    rgb(0x15110f),
    rgb(0x3a2417),
    rgb(0x6b4226),
    rgb(0xa8743e),
    rgb(0xd9b26f),
    rgb(0x93331d),
    rgb(0x9a9894),
    rgb(0xc4488a),
];
const LIPS: [Color; 6] = [
    rgb(0xb8293a),
    rgb(0xd2606a),
    rgb(0xe08a86),
    rgb(0x8e2f45),
    rgb(0x6d2138),
    rgb(0xc9506f),
];
pub(super) const EYES: [Color; 6] = [
    rgb(0x543820),
    rgb(0x7d5a2c),
    rgb(0x54743c),
    rgb(0x3f7f9f),
    rgb(0x2f5fa8),
    rgb(0x7c8790),
];
pub(super) const CLOTH: [Color; 12] = [
    rgb(0x17171c),
    rgb(0x4d515c),
    rgb(0xebebe6),
    rgb(0x2b3b5c),
    rgb(0x3f7fb8),
    rgb(0x3d8f7a),
    rgb(0x5f7a3a),
    rgb(0xe3b341),
    rgb(0xdd7a35),
    rgb(0xb3282d),
    rgb(0xd9628f),
    rgb(0x7a4fa3),
];

const BUILD: [(&str, PersonNumber, [f32; 2]); 6] = [
    ("Woman to man", PersonNumber::Man, [0.0, 1.0]),
    ("Height", PersonNumber::Tall, [1.4, 2.2]),
    ("Age", PersonNumber::Age, [18.0, 90.0]),
    ("Muscle", PersonNumber::Muscle, [0.0, 1.0]),
    ("Weight", PersonNumber::Weight, [0.0, 1.0]),
    ("Proportions", PersonNumber::Ideal, [0.0, 1.0]),
];
const LOOKS: [(&str, PersonNumber, [f32; 2]); 3] = [
    ("African", PersonNumber::Looks(0), [0.0, 1.0]),
    ("Asian", PersonNumber::Looks(1), [0.0, 1.0]),
    ("European", PersonNumber::Looks(2), [0.0, 1.0]),
];
const FACE: [&str; 5] = ["Head", "Eyes", "Nose", "Mouth", "Ears"];
/// The group of a face that isn't about its shape. Only someone real has it.
pub(super) const MAKE_UP: &str = "Make-up";
const ON_FACE: [(&str, PersonNumber, [f32; 2]); 4] = [
    ("Blush", PersonNumber::Blush, [0.0, 1.0]),
    ("Freckles", PersonNumber::Freckles, [0.0, 1.0]),
    ("Eyeliner", PersonNumber::Liner, [0.0, 1.0]),
    ("Lipstick", PersonNumber::Lipstick, [0.0, 1.0]),
];
const HANGS: [(&str, PersonNumber, [f32; 2]); 2] = [
    ("Fringe", PersonNumber::Fringe, [0.0, 1.0]),
    ("Side locks", PersonNumber::Locks, [0.0, 1.0]),
];
const STYLES: [(&str, Style, &str); 2] = [
    (
        "Realistic",
        Style::Real,
        "Strands of hair, and skin to see from near",
    ),
    (
        "Simple",
        Style::Simple,
        "Smooth, and light enough for a crowd",
    ),
];
const PAINTS: [(&str, Paint, &str); 3] = [
    ("More", Paint::More, "The bone moves it more"),
    ("Less", Paint::Less, "The bone moves it less"),
    ("Smooth", Paint::Smooth, "Even it out"),
];

/// A slider for something of a face or a body.
fn detail(slider: Slider) -> (&'static str, PersonNumber, [f32; 2]) {
    let number = PersonNumber::Detail(slider.name);
    (slider.name, number, [slider.least, 1.0])
}

/// Whether they are drawn to be seen from near.
fn is_real(who: &Someone) -> bool {
    who.person().is_some_and(|own| own.style == Style::Real)
}

/// Without what every bone of an animation library has before its name.
fn short(name: &str) -> &str {
    name.strip_prefix("mixamorig:").unwrap_or(name)
}

const fn act(act: PersonAct) -> Act {
    Act::Person(act)
}

impl Editor {
    #[view]
    pub(crate) fn person_screen(&self, who: &Someone) -> View<Act> {
        let tabs = match who.person() {
            Some(_) => &PersonTab::LIST[..],
            None => &PersonTab::HAND[..],
        };
        let shown = who.moves();
        let moves: Vec<_> = std::iter::once((None, "Stand still".to_owned()))
            .chain(shown.into_iter().map(|name| (Some(name.clone()), name)))
            .collect();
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
                    "Cancel",
                    icon = X,
                    variant = Quiet,
                    on_press = act(PersonAct::Leave),
                ),
                undo: IconButton(
                    Undo2,
                    label = "Undo",
                    enabled = !who.undo.is_empty(),
                    on_press = Undo,
                ),
                redo: IconButton(
                    Redo2,
                    label = "Redo",
                    enabled = !who.redo.is_empty(),
                    on_press = Redo,
                ),
                name: TextField(
                    "Name",
                    value = who.name.clone(),
                    width = 180,
                    on_change = |name| act(PersonAct::Name(name)),
                    on_submit = |name| act(PersonAct::Name(name)),
                ),
                // However long a message is, the bar stays as it is.
                message: Row {
                    height: 34,
                    align: Center,
                    note: Text(
                        if self.status.is_empty() {
                            who.note()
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
                    file: Button(
                        "Save a file…",
                        icon = Download,
                        variant = Quiet,
                        tooltip = "A .glb for any game or 3D program",
                        on_press = act(PersonAct::SaveFile),
                    ),
                    done: Button(
                        "Done",
                        icon = Check,
                        variant = Primary,
                        on_press = act(PersonAct::Done),
                    ),
                },
            },
            leaving: if who.leaving {
                Row {
                    gap: style::BAR,
                    padding: style::BAR,
                    align: Center,
                    style: Style { fill: Navigation },
                    ask: Text("Throw away what you changed?", role = Label),
                    stay: Button(
                        "Keep going",
                        variant = Primary,
                        on_press = act(PersonAct::Stay),
                    ),
                    leave: Button("Throw it away", on_press = act(PersonAct::Leave)),
                }
            },
            middle: Row {
                height: Fill,
                align: Stretch,
                side: Column {
                    width: 268,
                    height: Fill,
                    align: Stretch,
                    style: Style { fill: Navigation },
                    tabs: Row {
                        gap: style::TIGHT,
                        padding: style::SMALL,
                        tab: for (tab, name) in tabs.iter().copied() {
                            Button(
                                name,
                                key = name,
                                variant = if who.tab == tab { Secondary } else { Quiet },
                                on_press = act(PersonAct::Tab(tab)),
                            )
                        },
                    },
                    // Another tab begins at its top.
                    list: for tab in [who.tab] {
                        Scroll {
                            key: format!("{tab:?}"),
                            height: Fill,
                            padding: style::PANEL,
                            gap: style::GROUP,
                            body: if who.tab == PersonTab::Body {
                                self.body_list(who)
                            },
                            face: if who.tab == PersonTab::Face {
                                self.face_list(who)
                            },
                            hair: if who.tab == PersonTab::Hair {
                                self.hair_list(who)
                            },
                            clothes: if who.tab == PersonTab::Clothes {
                                self.clothes_list(who)
                            },
                            bones: if matches!(who.tab, PersonTab::Bones | PersonTab::Weights) {
                                self.bone_list(who)
                            },
                            materials: if who.tab == PersonTab::Materials {
                                self.material_list(who)
                            },
                        }
                    },
                },
                center: Column {
                    height: Fill,
                    align: Stretch,
                    tools: Row {
                        gap: style::BAR,
                        padding: style::SMALL,
                        align: Center,
                        style: Style { fill: Content },
                        play: IconButton(
                            if who.does.is_some() { Pause } else { Play },
                            label = if who.does.is_some() {
                                "Stand still"
                            } else {
                                "Walk"
                            },
                            on_press = Play,
                        ),
                        moves: Column {
                            width: 180,
                            does: Select(
                                "Move",
                                options = moves,
                                selected = who.does.clone(),
                                on_change = |does| act(PersonAct::Move(does)),
                            ),
                        },
                        rest: Row {
                            justify: End,
                            hand: if who.person().is_some() {
                                Button(
                                    "Edit by hand",
                                    icon = Pencil,
                                    variant = Quiet,
                                    tooltip = "Bones, weights and materials, without the sliders",
                                    on_press = act(PersonAct::ByHand),
                                )
                            },
                        },
                    },
                    viewport: self.person_view(who),
                },
                inspector: Scroll {
                    width: 268,
                    height: Fill,
                    padding: style::PANEL,
                    gap: style::GROUP,
                    style: Style { fill: Navigation },
                    bone: if who.tab == PersonTab::Bones {
                        self.bone_panel(who)
                    },
                    brush: if who.tab == PersonTab::Weights {
                        self.brush_panel(who)
                    },
                    part: if let Some(part) = who.picked {
                        self.part_panel(who, part)
                    },
                },
            },
        }
    }

    #[view]
    fn person_view(&self, who: &Someone) -> View<Act> {
        let camera = who.camera;
        let shows = matches!(who.tab, PersonTab::Bones | PersonTab::Weights) && who.does.is_none();
        let bones = if shows { who.bones() } else { Vec::new() };
        let picked = who.bone;
        let weights = who.tab == PersonTab::Weights;
        let ring = who
            .over
            .filter(|_| weights)
            .map(|at| (at, who.brush.radius));
        Canvas(
            "What they look like",
            effect = VIEWPORT_EFFECT,
            animated = who.does.is_some(),
            draw = move |world, canvas, size| {
                let view = rndr_motion::View { camera, size };
                let lines = bones
                    .iter()
                    .map(|(id, at, on)| (*at, *on, Some(*id) == picked));
                overlay::bones(world, canvas, view, lines, weights, NEAR * 0.35);
                if let Some((at, radius)) = ring {
                    overlay::ring(world, canvas, view, at, radius);
                }
            },
            on_pointer = |event| act(PersonAct::View(event)),
        )
    }

    /// One slider, with its number.
    #[view]
    fn person_slider(
        &self,
        who: &Someone,
        name: &str,
        which: PersonNumber,
        range: [f32; 2],
    ) -> View<Act> {
        let value = who.number(which);
        let [least, most] = range;
        let text = match which {
            PersonNumber::Tall => format!("{value:.2} m"),
            PersonNumber::Age => format!("{value:.0}"),
            PersonNumber::BrushSize => format!("{:.0} cm", value * 100.0),
            _ => format!("{:.0}", value * 100.0),
        };
        let step = if which == PersonNumber::Age {
            1.0
        } else {
            0.01
        };
        Column {
            head: Row {
                align: Center,
                justify: SpaceBetween,
                name: Text(name, role = Label),
                value: Row {
                    justify: End,
                    number: Text(text, role = Caption),
                },
            },
            slider: Slider(
                name,
                value = value,
                min = least,
                max = most,
                step = step,
                show_label = false,
                on_change = move |to| act(PersonAct::Slide(which, to as f32)),
                on_release = LetGo,
            ),
        }
    }

    #[view]
    fn person_sliders(
        &self,
        who: &Someone,
        all: Vec<(&'static str, PersonNumber, [f32; 2])>,
    ) -> View<Act> {
        Column {
            gap: style::SMALL,
            number: for (name, which, range) in all {
                Column {
                    key: name,
                    set: self.person_slider(who, name, which, range),
                }
            },
        }
    }

    #[view]
    fn chance(&self, name: &str) -> View<Act> {
        Button(name, icon = Sparkles, on_press = act(PersonAct::Chance))
    }

    #[view]
    fn body_list(&self, who: &Someone) -> View<Act> {
        let details = sliders().filter(|s| s.group == "Body").map(detail);
        let drawn = who.person().map(|person| person.style);
        Column {
            gap: style::GROUP,
            chance: self.chance("Surprise me"),
            drawn: Row {
                gap: style::TIGHT,
                kind: for (name, kind, hint) in STYLES {
                    Button(
                        name,
                        key = name,
                        tooltip = hint,
                        variant = if drawn == Some(kind) {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = act(PersonAct::Style(kind)),
                    )
                },
            },
            build: self.person_sliders(who, BUILD.to_vec()),
            looks: Column {
                gap: style::SMALL,
                title: Text("Looks", role = Overline),
                all: self.person_sliders(who, LOOKS.to_vec()),
            },
            more: Button(
                "More",
                icon = if who.more { ChevronDown } else { ChevronRight },
                variant = Quiet,
                on_press = act(PersonAct::More),
            ),
            details: if who.more {
                self.person_sliders(who, details.collect())
            },
        }
    }

    #[view]
    fn face_list(&self, who: &Someone) -> View<Act> {
        let details = sliders().filter(|s| s.group == who.group).map(detail);
        let mut details: Vec<_> = details.collect();
        let mut groups = FACE.to_vec();
        if is_real(who) {
            groups.push(MAKE_UP);
        }
        if who.group == MAKE_UP {
            details.extend(ON_FACE);
        }
        Column {
            gap: style::GROUP,
            chance: self.chance("Surprise me"),
            groups: Column {
                gap: style::TIGHT,
                rows: for (at, groups) in groups.chunks(3).enumerate() {
                    Row {
                        key: at,
                        gap: style::TIGHT,
                        group: for group in groups.iter().copied() {
                            Button(
                                group,
                                key = group,
                                variant = if who.group == group { Secondary } else { Quiet },
                                on_press = act(PersonAct::Group(group)),
                            )
                        },
                    }
                },
            },
            details: self.person_sliders(who, details),
        }
    }

    #[view]
    fn hair_list(&self, who: &Someone) -> View<Act> {
        let own = who.person();
        let hair = own.and_then(|person| person.hair);
        let beard = own.and_then(|person| person.beard);
        let kinds = std::iter::once((None, "None")).chain(Hair::ALL.map(|h| (Some(h), h.name())));
        let kinds: Vec<_> = kinds.collect();
        let beards = std::iter::once((None, "None")).chain(Beard::ALL.map(|b| (Some(b), b.name())));
        let beards: Vec<_> = beards.collect();
        Column {
            gap: style::GROUP,
            chance: self.chance("Surprise me"),
            hair: Column {
                gap: style::TIGHT,
                title: Text("Hair", role = Overline),
                rows: for (at, kinds) in kinds.chunks(2).enumerate() {
                    Row {
                        key: at,
                        gap: style::TIGHT,
                        kind: for (kind, name) in kinds.iter().copied() {
                            Button(
                                name,
                                key = name,
                                variant = if hair == kind { Secondary } else { Quiet },
                                on_press = act(PersonAct::Hair(kind)),
                            )
                        },
                    }
                },
            },
            hangs: if is_real(who) && !matches!(hair, None | Some(Hair::Buzz)) {
                self.person_sliders(who, HANGS.to_vec())
            },
            beard: Column {
                gap: style::TIGHT,
                title: Text("Beard", role = Overline),
                rows: for (at, beards) in beards.chunks(2).enumerate() {
                    Row {
                        key: at,
                        gap: style::TIGHT,
                        kind: for (kind, name) in beards.iter().copied() {
                            Button(
                                name,
                                key = name,
                                variant = if beard == kind { Secondary } else { Quiet },
                                on_press = act(PersonAct::Beard(kind)),
                            )
                        },
                    }
                },
            },
            file: Button(
                "From a file…",
                icon = Upload,
                variant = Quiet,
                tooltip = "GLB, GLTF, FBX",
                on_press = act(PersonAct::WearFile),
            ),
        }
    }

    #[view]
    fn clothes_list(&self, who: &Someone) -> View<Act> {
        let own = who.person();
        let clothes = own.map_or(&[][..], |person| &person.clothes);
        let worn = own.map_or(&[][..], |person| &person.worn);
        let sewn = clothes.iter().enumerate();
        let sewn = sewn.map(|(at, g)| (PersonPart::Clothes(at), g.cut.name().to_owned()));
        let files = worn.iter().enumerate();
        let files = files.map(|(at, worn)| (PersonPart::Worn(at), worn.name.clone()));
        let wears: Vec<_> = sewn.chain(files).enumerate().collect();
        let others = Cut::ALL.into_iter();
        let others: Vec<_> = others
            .filter(|cut| clothes.iter().all(|garment| garment.cut != *cut))
            .collect();
        Column {
            gap: style::GROUP,
            chance: self.chance("Surprise me"),
            wears: Column {
                gap: style::TIGHT,
                title: Text("Wearing", role = Overline),
                part: for (at, (part, name)) in wears {
                    Button(
                        name,
                        key = at,
                        variant = if who.picked == Some(part) {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = act(PersonAct::Pick(part)),
                    )
                },
            },
            others: Column {
                gap: style::TIGHT,
                title: Text("Put on", role = Overline),
                rows: for (at, others) in others.chunks(2).enumerate() {
                    Row {
                        key: at,
                        gap: style::TIGHT,
                        cut: for cut in others.iter().copied() {
                            Button(
                                cut.name(),
                                key = cut.name(),
                                icon = Plus,
                                variant = Quiet,
                                on_press = act(PersonAct::Wear(cut)),
                            )
                        },
                    }
                },
                file: Button(
                    "From a file…",
                    icon = Upload,
                    variant = Quiet,
                    tooltip = "GLB, GLTF, FBX",
                    on_press = act(PersonAct::WearFile),
                ),
            },
        }
    }

    #[view]
    fn bone_list(&self, who: &Someone) -> View<Act> {
        let rig = who.character().map(|own| &own.rig);
        // What hangs from a bone is right after it.
        let mut all = Vec::new();
        if let Some(rig) = rig {
            let roots = rig.bones().filter(|(_, b)| b.parent().is_none());
            let mut next: Vec<_> = roots.map(|(id, _)| (id, 0)).collect();
            next.reverse();
            while let Some((id, deep)) = next.pop() {
                let name = rig.bone(id).map_or("", |bone| &bone.name);
                all.push((id, deep, short(name).to_owned()));
                let mut children: Vec<_> = rig.children(id).map(|id| (id, deep + 1)).collect();
                children.reverse();
                next.extend(children);
            }
        }
        Column {
            gap: style::TIGHT,
            bone: for (at, (id, deep, name)) in all.into_iter().enumerate() {
                Row {
                    key: at,
                    // A hand is a long way from the hips, and there has to be room for its name.
                    indent: Row {
                        width: Size::Px(deep.min(9) as f32 * style::BAR),
                    },
                    name: Button(
                        name,
                        variant = if who.bone == Some(id) {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = act(PersonAct::Bone(id)),
                    ),
                }
            },
        }
    }

    #[view]
    fn material_list(&self, who: &Someone) -> View<Act> {
        let own = who.character();
        let names = own.map_or(&[][..], |own| &own.materials);
        Column {
            gap: style::TIGHT,
            material: for (at, material) in names.iter().enumerate() {
                Button(
                    &material.name,
                    key = at,
                    variant = if who.picked == Some(PersonPart::Material(at)) {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = act(PersonAct::Pick(PersonPart::Material(at))),
                )
            },
        }
    }

    #[view]
    fn bone_panel(&self, who: &Someone) -> View<Act> {
        let bone = who.picked_bone().map(|(_, bone)| bone);
        let own = who.character();
        let on = bone.and_then(|bone| own?.rig.bone(bone.parent()?));
        let on = on.map_or("Nothing", |on| short(&on.name)).to_owned();
        Column {
            gap: style::GROUP,
            name: if let Some(bone) = bone {
                TextField(
                    "Name of the bone",
                    value = bone.name.clone(),
                    on_submit = |name| act(PersonAct::BoneName(name)),
                )
            },
            at: if let Some(bone) = bone {
                Column {
                    gap: style::SMALL,
                    title: Text("Position", role = Label),
                    axis: for (axis, name) in ["X", "Y", "Z"].into_iter().enumerate() {
                        NumberField(
                            name,
                            key = name,
                            value = (f64::from(bone.at[axis]) * 1000.0).round() / 1000.0,
                            step = 0.01,
                            on_change = move |to| act(PersonAct::BoneTo(axis, to as f32)),
                        )
                    },
                }
            },
            hangs: if bone.is_some() {
                Column {
                    gap: style::SMALL,
                    title: Text("Hangs from {on}", role = Label),
                    attach: Button(
                        if who.attaching {
                            "Pick the bone…"
                        } else {
                            "Hang it from another"
                        },
                        icon = Link,
                        variant = if who.attaching { Secondary } else { Quiet },
                        on_press = act(PersonAct::AttachBone),
                    ),
                }
            },
            does: Column {
                gap: style::TIGHT,
                add: Button(
                    "Add a bone",
                    icon = Plus,
                    on_press = act(PersonAct::AddBone),
                ),
                remove: Button(
                    "Remove this bone",
                    icon = Trash2,
                    variant = Quiet,
                    on_press = act(PersonAct::RemoveBone),
                ),
            },
            bind: Button(
                "Fit the skin to the bones",
                variant = Quiet,
                tooltip = "Every place goes with the bones near it",
                on_press = act(PersonAct::Bind),
            ),
        }
    }

    #[view]
    fn brush_panel(&self, who: &Someone) -> View<Act> {
        let size = ("Size", PersonNumber::BrushSize, RADIUS);
        let strength = ("Strength", PersonNumber::BrushStrength, [0.01, 1.0]);
        Column {
            gap: style::GROUP,
            paint: Row {
                gap: style::TIGHT,
                kind: for (name, paint, hint) in PAINTS {
                    Button(
                        name,
                        key = name,
                        tooltip = hint,
                        variant = if who.brush.paint == paint {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = act(PersonAct::Brush(paint)),
                    )
                },
            },
            numbers: self.person_sliders(who, vec![size, strength]),
            hint: Text("Red goes with the bone, blue doesn't.", role = Caption),
        }
    }

    /// What a part looks like, and how it is cut.
    #[view]
    fn part_panel(&self, who: &Someone, part: PersonPart) -> View<Act> {
        let own = who.person();
        let name = match part {
            PersonPart::Skin => "Skin".to_owned(),
            PersonPart::Eyes => "Eyes".to_owned(),
            PersonPart::Lips => "Lipstick".to_owned(),
            PersonPart::Hair => "Hair".to_owned(),
            PersonPart::Clothes(at) => {
                let garment = own.and_then(|own| own.clothes.get(at));
                garment.map_or(String::new(), |garment| garment.cut.name().into())
            }
            PersonPart::Worn(at) => {
                let worn = own.and_then(|own| own.worn.get(at));
                worn.map_or(String::new(), |worn| worn.name.clone())
            }
            PersonPart::Material(at) => {
                let material = who.character().and_then(|own| own.materials.get(at));
                material.map_or(String::new(), |material| material.name.clone())
            }
        };
        let cut = match part {
            PersonPart::Clothes(at) => own.and_then(|own| own.clothes.get(at)).map(|g| g.cut),
            _ => None,
        };
        let shape = cut.map_or(Vec::new(), |cut| {
            let all = [
                ("Sleeves", PersonNumber::Sleeves, cut.sleeves()),
                ("Length", PersonNumber::Length, cut.length()),
                ("Loose", PersonNumber::Loose, cut.loose()),
            ];
            let has = all.into_iter().filter(|(_, _, first)| first.is_some());
            has.map(|(name, which, _)| (name, which, [0.0, 1.0]))
                .collect()
        });
        let worn = match part {
            PersonPart::Worn(at) => own.and_then(|own| own.worn.get(at)),
            _ => None,
        };
        let material = match part {
            PersonPart::Material(at) => who
                .character()
                .and_then(|own| own.materials.get(at))
                .map(|material| (at, material)),
            _ => None,
        };
        let swatches = match part {
            PersonPart::Skin => &SKIN[..],
            PersonPart::Hair => &HAIR[..],
            PersonPart::Eyes => &EYES[..],
            PersonPart::Lips => &LIPS[..],
            _ => &CLOTH[..],
        };
        let finish = who.finish(part).unwrap_or(super::PLAIN);
        let color = Color {
            a: 1.0,
            ..finish.color
        };
        let surface = [
            ("Rough", finish.roughness, true),
            ("Metal", finish.metallic, false),
        ];
        Column {
            gap: style::GROUP,
            title: Text(name, role = Overline),
            shape: if !shape.is_empty() {
                self.person_sliders(who, shape)
            },
            color: ColorPicker(
                "Color",
                value = color,
                swatches = swatches.iter().copied(),
                on_change = move |color| act(PersonAct::Color(part, color)),
                on_commit = move |color| act(PersonAct::Color(part, color)),
            ),
            surface: if !matches!(part, PersonPart::Eyes | PersonPart::Lips) {
                Column {
                    gap: style::SMALL,
                    number: for (name, value, rough) in surface {
                        Slider(
                            name,
                            key = name,
                            value = value,
                            max = 1,
                            step = 0.01,
                            on_change = move |to| {
                                let to = to as f32;
                                act(if rough {
                                    PersonAct::Rough(part, to)
                                } else {
                                    PersonAct::Metal(part, to)
                                })
                            },
                            on_release = LetGo,
                        )
                    },
                }
            },
            material: if let Some((at, material)) = material {
                Column {
                    gap: style::SMALL,
                    clear: Slider(
                        "See-through",
                        value = 1.0 - material.color.a,
                        max = 1,
                        step = 0.01,
                        on_change = move |to| act(PersonAct::SeeThrough(at, to as f32)),
                        on_release = LetGo,
                    ),
                    glow: ColorWell(
                        "Glow",
                        value = material.glow,
                        on_change = move |color| act(PersonAct::Glow(at, color)),
                        on_commit = move |color| act(PersonAct::Glow(at, color)),
                    ),
                    sides: Checkbox(
                        "Seen from both sides",
                        checked = material.two_sided,
                        on_change = move |is| act(PersonAct::TwoSided(at, is)),
                    ),
                }
            },
            worn: if let Some(worn) = worn {
                Column {
                    gap: style::SMALL,
                    hides: Checkbox(
                        "Hide the skin under it",
                        checked = worn.hides_skin,
                        on_change = |hides| act(PersonAct::HidesSkin(hides)),
                    ),
                    own: if worn.finish.is_some() {
                        Button(
                            "Use its own colors",
                            variant = Quiet,
                            on_press = act(PersonAct::AsItWas),
                        )
                    },
                }
            },
            pictures: if let Some(maps) = who.maps(part) {
                Column {
                    gap: style::TIGHT,
                    open: Button(
                        "Pictures",
                        icon = if who.pictures {
                            ChevronDown
                        } else {
                            ChevronRight
                        },
                        variant = Quiet,
                        on_press = act(PersonAct::Pictures),
                    ),
                    each: for (which, name, hint) in PersonPicture::ALL {
                        if who.pictures {
                            Row {
                                key: name,
                                align: Center,
                                justify: SpaceBetween,
                                pick: Button(
                                    name,
                                    icon = if which.of(maps).is_some() {
                                        Check
                                    } else {
                                        Upload
                                    },
                                    variant = Quiet,
                                    tooltip = hint,
                                    on_press = act(PersonAct::Picture(part, which)),
                                ),
                                clear: if which.of(maps).is_some() {
                                    IconButton(
                                        X,
                                        label = "Take away {name}",
                                        on_press = act(PersonAct::NoPicture(part, which)),
                                    )
                                },
                            }
                        }
                    },
                }
            },
            off: if matches!(part, PersonPart::Clothes(_) | PersonPart::Worn(_)) {
                Button(
                    "Take it off",
                    icon = Trash2,
                    variant = Quiet,
                    on_press = act(PersonAct::TakeOff),
                )
            },
        }
    }
}
