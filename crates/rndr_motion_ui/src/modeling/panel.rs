//! The steps that made something, beside the view.

use rndr_kit::{view, View};
use rndr_motion::glam::Vec3;
use rndr_motion::{Step, What};

use super::ribs::blend;
use super::{Glass, Part, StepAct, StepNumber};
use crate::editor::{Act, Editor, Field};
use crate::screen::MODELING;
use crate::style;

const HALVES: [(&str, Vec3); 3] = [
    ("Left, right", Vec3::X),
    ("Up, down", Vec3::Y),
    ("Front, back", Vec3::Z),
];

/// What there is to say about a corner of a cross-section.
const CORNER: [(&str, StepNumber); 3] = [
    ("Across", StepNumber::Corner(0)),
    ("Up", StepNumber::Corner(1)),
    ("Round", StepNumber::Round),
];

impl Editor {
    /// The steps that made the selected object, and all there is to change about one.
    #[view]
    pub(crate) fn step_list(&self) -> View<Act> {
        let shown = self.shown_step().map(|(_, step)| step);
        let has_mirror = self
            .made_one()
            .is_some_and(|made| Glass::of(&made.design).is_some());
        Column {
            gap: style::TIGHT,
            title: Text(
                if self.is_still() { "Steps" } else { "Model it" },
                role = Label,
            ),
            tools: if !self.is_still() {
                Row {
                    tool: for (name, icon, keys, mode) in MODELING {
                        Button(
                            name,
                            key = name,
                            icon = icon,
                            tooltip = "Key {keys}",
                            variant = if self.mode == mode { Secondary } else { Quiet },
                            on_press = Act::Mode(mode),
                        )
                    },
                }
            },
            step: for (id, name, icon, problem) in self.steps() {
                Column {
                    key: id,
                    row: Button(
                        name,
                        icon = if problem.is_some() {
                            AlertTriangle
                        } else {
                            icon
                        },
                        variant = if self.model.step == Some(id) {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = Act::Model(StepAct::Pick(id)),
                    ),
                    problem: if let Some(problem) = problem {
                        Text(problem.to_string(), role = Caption)
                    },
                    set: if let Some(step) = shown.as_ref().filter(|step| step.id == id) {
                        self.step_settings(step)
                    },
                }
            },
            mirror: if !has_mirror {
                Button(
                    "Mirror it",
                    icon = Copy,
                    tooltip = "One half makes the other",
                    on_press = Act::Model(StepAct::Mirror),
                )
            },
            cad_ops: Row {
                gap: style::TIGHT,
                shell: Button(
                    "Shell",
                    icon = Square,
                    tooltip = "Hollow into a thin-walled shell",
                    variant = Quiet,
                    on_press = Act::Model(StepAct::Shell),
                ),
                array: Button(
                    "Array",
                    icon = Layers,
                    tooltip = "Repeat in a linear or radial array",
                    variant = Quiet,
                    on_press = Act::Model(StepAct::Array),
                ),
                sweep: Button(
                    "Sweep",
                    icon = PenTool,
                    tooltip = "Add a swept tube along a curve",
                    variant = Quiet,
                    on_press = Act::Model(StepAct::Sweep),
                ),
            },
        }
    }

    #[view]
    fn step_settings(&self, step: &Step) -> View<Act> {
        let is_first = self
            .made_one()
            .and_then(|made| Some(made.design.steps.first()?.id == step.id))
            .unwrap_or(false);
        let is_drawn = matches!(step.what, What::Pull { .. } | What::Spin { .. });
        let cuts = (!is_first
            && (step.what.spot().is_some() || matches!(step.what, What::Sweep { .. })))
        .then(|| step.what.cuts());
        let round = match step.what {
            What::Bevel { round, .. } => Some(round),
            _ => None,
        };
        let toward = match step.what {
            What::Mirror { toward, .. } => Some(toward),
            _ => None,
        };
        let array_radial = match step.what {
            What::Array { kind } => Some(matches!(kind, rndr_motion::ArrayKind::Radial { .. })),
            _ => None,
        };
        let sweep_smooth = match step.what {
            What::Sweep { smooth, .. } => Some(smooth),
            _ => None,
        };
        let ribs = matches!(step.what, What::Blend { .. });
        Column {
            gap: style::BAR,
            padding: style::BAR,
            cuts: if let Some(cuts) = cuts {
                Row {
                    gap: style::SMALL,
                    cut: Button(
                        "Cut in",
                        variant = if cuts { Secondary } else { Quiet },
                        on_press = Act::Model(StepAct::Cuts(true)),
                    ),
                    add: Button(
                        "Stand out",
                        variant = if cuts { Quiet } else { Secondary },
                        on_press = Act::Model(StepAct::Cuts(false)),
                    ),
                }
            },
            round: if let Some(round) = round {
                Row {
                    gap: style::SMALL,
                    round: Button(
                        "Round",
                        variant = if round { Secondary } else { Quiet },
                        on_press = Act::Model(StepAct::Round(true)),
                    ),
                    flat: Button(
                        "Flat",
                        variant = if round { Quiet } else { Secondary },
                        on_press = Act::Model(StepAct::Round(false)),
                    ),
                    all: Button(
                        "All edges",
                        variant = Quiet,
                        on_press = Act::Model(StepAct::AllEdges),
                    ),
                }
            },
            array_kind: if let Some(radial) = array_radial {
                Row {
                    gap: style::SMALL,
                    linear: Button(
                        "Linear",
                        variant = if radial { Quiet } else { Secondary },
                        on_press = Act::Model(StepAct::ArrayRadial(false)),
                    ),
                    radial: Button(
                        "Radial",
                        variant = if radial { Secondary } else { Quiet },
                        on_press = Act::Model(StepAct::ArrayRadial(true)),
                    ),
                }
            },
            sweep_kind: if let Some(smooth) = sweep_smooth {
                Row {
                    gap: style::SMALL,
                    smooth: Button(
                        "Smooth",
                        variant = if smooth { Secondary } else { Quiet },
                        on_press = Act::Model(StepAct::Smooth(true)),
                    ),
                    straight: Button(
                        "Straight",
                        variant = if smooth { Quiet } else { Secondary },
                        on_press = Act::Model(StepAct::Smooth(false)),
                    ),
                }
            },
            halves: if let Some(toward) = toward {
                Column {
                    gap: style::TIGHT,
                    half: for (name, way) in HALVES {
                        Button(
                            name,
                            key = name,
                            tooltip = "Press again to keep the other half",
                            variant = if toward.dot(way).abs() > 0.5 {
                                Secondary
                            } else {
                                Quiet
                            },
                            on_press = Act::Model(StepAct::Toward(way)),
                        )
                    },
                }
            },
            ribs: if ribs {
                self.rib_settings(step)
            },
            number: for (name, which) in self.step_numbers() {
                Column {
                    key: name,
                    row: self.number_row(name, which),
                }
            },
            draw: if is_drawn {
                Button(
                    "Change the drawing",
                    icon = Pencil,
                    on_press = Act::Model(StepAct::Redraw),
                )
            },
            remove: if !is_first {
                Button(
                    "Remove this step",
                    icon = Trash2,
                    variant = Quiet,
                    tooltip = "Key Delete",
                    on_press = Act::Model(StepAct::Remove),
                )
            },
        }
    }

    #[view]
    fn rib_settings(&self, step: &Step) -> View<Act> {
        let smooth = matches!(step.what, What::Blend { smooth: true, .. });
        let count = blend(step).map_or(0, |(_, ribs)| ribs.len());
        let corners = blend(step).map_or(0, |(_, ribs)| ribs[0].outline.len());
        let picked = self.model.rib;
        let corner = picked.and_then(|(_, corner)| corner);
        Column {
            gap: style::BAR,
            smooth: Row {
                gap: style::SMALL,
                smooth: Button(
                    "Smooth",
                    variant = if smooth { Secondary } else { Quiet },
                    on_press = Act::Model(StepAct::Smooth(true)),
                ),
                straight: Button(
                    "Straight",
                    variant = if smooth { Quiet } else { Secondary },
                    on_press = Act::Model(StepAct::Smooth(false)),
                ),
            },
            section: self.stepper("Section", picked.map(|(rib, _)| rib), count, count > 2),
            along: if picked.is_some() {
                self.number_row("Along", StepNumber::Rib)
            },
            corner: if picked.is_some() {
                self.stepper("Corner", corner, corners, corners > 3)
            },
            place: if corner.is_some() {
                Column {
                    gap: style::SMALL,
                    number: for (name, which) in CORNER {
                        Column {
                            key: name,
                            row: self.number_row(name, which),
                        }
                    },
                }
            },
        }
    }

    /// Goes from one section or corner to the next, adds one after it or takes it out.
    #[view]
    fn stepper(&self, name: &str, at: Option<usize>, count: usize, can_go: bool) -> View<Act> {
        let what = if name == "Corner" {
            Part::Corner
        } else {
            Part::Section
        };
        let at = at.map(|at| at + 1);
        Column {
            head: Row {
                align: Center,
                back: IconButton(
                    ChevronLeft,
                    label = "{name} before",
                    on_press = Act::Model(StepAct::Next(what, false)),
                ),
                which: Text(
                    match at {
                        Some(at) => format!("{name} {at} of {count}"),
                        None => format!("{count} {}s", name.to_lowercase()),
                    },
                    role = Caption,
                ),
                next: IconButton(
                    ChevronRight,
                    label = "{name} after",
                    on_press = Act::Model(StepAct::Next(what, true)),
                ),
                add: if at.is_some() || what == Part::Section {
                    IconButton(
                        Plus,
                        label = "Add a {name.to_lowercase()}",
                        on_press = Act::Model(StepAct::Add(what)),
                    )
                },
                remove: if at.is_some() && can_go {
                    IconButton(
                        Trash2,
                        label = "Remove this {name.to_lowercase()}",
                        on_press = Act::Model(StepAct::TakeOut(what)),
                    )
                },
            },
        }
    }

    #[view]
    fn number_row(&self, name: &str, which: StepNumber) -> View<Act> {
        Row {
            align: Center,
            justify: SpaceBetween,
            name: Text(name, role = Caption),
            value: TextField(
                name,
                value = self.text(Field::Step(which)),
                width = 84,
                on_change = Type(Field::Step(which)),
                on_submit = Submit(Field::Step(which)),
            ),
        }
    }
}
