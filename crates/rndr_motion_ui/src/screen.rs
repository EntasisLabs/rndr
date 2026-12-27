//! What the editor looks like.

use rndr_kit::{view, Size, Style, UiConsumer, View};
use rndr_motion::{Ease, Property, Tool};

use crate::editor::{Act, Editor, Field, Mode};
use crate::{overlay, style, timeline, VIEWPORT_EFFECT};

const TOOLS: [(&str, Mode); 4] = [
    ("Move", Mode::Handles(Tool::Move)),
    ("Rotate", Mode::Handles(Tool::Rotate)),
    ("Scale", Mode::Handles(Tool::Scale)),
    ("Draw", Mode::Draw),
];
const AXES: [&str; 3] = ["X", "Y", "Z"];

const PANEL: Style = Style::new().fill(rndr_kit::Token::Navigation);

impl UiConsumer for Editor {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            align: Stretch,
            style: Style { fill: Canvas },
            toolbar: self.toolbar(),
            middle: Row {
                height: Fill,
                align: Stretch,
                scene: self.objects(),
                viewport: self.viewport_panel(),
                inspector: self.inspector(),
            },
            transport: self.transport(),
            timeline: self.timeline_panel(),
        }
    }

    fn handle(&mut self, action: Act) {
        self.act(action);
    }
}

impl Editor {
    #[view]
    fn toolbar(&self) -> View<Act> {
        Row {
            gap: style::BAR,
            padding: style::BAR,
            align: Center,
            style: PANEL,
            add: Button("Add cube", variant = Primary, on_press = Add),
            tools: Row {
                gap: style::TIGHT,
                width: Hug,
                align: Center,
                tool: for (name, mode) in TOOLS {
                    Button(
                        name,
                        key = name,
                        variant = if self.mode == mode { Secondary } else { Quiet },
                        on_press = Act::Mode(mode),
                    )
                },
            },
            undo: Button(
                "Undo",
                variant = Quiet,
                enabled = self.project.can_undo(),
                on_press = Undo,
            ),
            redo: Button(
                "Redo",
                variant = Quiet,
                enabled = self.project.can_redo(),
                on_press = Redo,
            ),
            save: Button(
                "Save",
                variant = Quiet,
                enabled = self.is_changed() || self.is_typing(),
                on_press = Save,
            ),
            status: Text(&self.status, role = Caption),
        }
    }

    #[view]
    fn objects(&self) -> View<Act> {
        Column {
            width: 184,
            height: Fill,
            padding: style::PANEL,
            gap: style::TIGHT,
            style: PANEL,
            title: Text("Scene", role = Overline),
            list: for object in self.document().objects() {
                Button(
                    &object.name,
                    key = object.id().0,
                    variant = if self.selected == Some(object.id()) {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = Select(object.id()),
                )
            },
            empty: if self.document().objects().is_empty() {
                Text("Add a cube to begin.", role = Caption)
            },
        }
    }

    #[view]
    fn viewport_panel(&self) -> View<Act> {
        let camera = self.camera;
        let cube = self.object().map(|o| o.cube_at(self.frame));
        let tool = match self.mode {
            Mode::Handles(tool) => Some(tool),
            Mode::Draw => None,
        };
        let active = self.held_axis().or(self.hover);
        // An outline under the pen gets in the way.
        let cube = cube.filter(|_| !self.is_drawing());
        Canvas(
            "Viewport",
            effect = VIEWPORT_EFFECT,
            animated = self.playing,
            draw = move |world, canvas, size| {
                if let Some(cube) = &cube {
                    let view = rndr_motion::View { camera, size };
                    overlay::draw(world, canvas, view, cube, tool, active);
                }
            },
            on_pointer = Viewport,
        )
    }

    #[view]
    fn inspector(&self) -> View<Act> {
        let drawn = self.object().is_some_and(|o| !o.drawings.is_empty());
        Column {
            width: 268,
            height: Fill,
            padding: style::PANEL,
            gap: style::PANEL,
            style: PANEL,
            title: Text("Inspector", role = Overline),
            empty: if self.object().is_none() {
                Text("Select an object to edit it.", role = Caption)
            },
            name: if self.object().is_some() {
                self.field("Name", Field::Name)
            },
            color: if self.object().is_some() {
                self.field("Color", Field::Color)
            },
            property: for property in Property::ALL {
                if self.object().is_some() {
                    Column {
                        key: timeline::name(property),
                        gap: style::SMALL,
                        head: Row {
                            align: Center,
                            justify: SpaceBetween,
                            name: Text(timeline::name(property), role = Label),
                            keyed: Button(
                                if self.has_key(property) {
                                    "Remove key"
                                } else {
                                    "Add key"
                                },
                                variant = Quiet,
                                on_press = ToggleKey(property),
                            ),
                        },
                        axes: Row {
                            gap: style::SMALL,
                            axis: for (axis, name) in AXES.into_iter().enumerate() {
                                Row {
                                    key: name,
                                    gap: style::SMALL,
                                    width: 78,
                                    align: Center,
                                    name: Text(name, role = Caption),
                                    value: TextField(
                                        "{timeline::name(property)} {name}",
                                        value = self.text(Field::Number(property, axis)),
                                        width = 64,
                                        on_change = Type(Field::Number(property, axis)),
                                        on_submit = Submit(Field::Number(property, axis)),
                                    ),
                                }
                            },
                        },
                    }
                }
            },
            erase: if drawn {
                Button("Erase drawings", variant = Quiet, on_press = EraseDrawings)
            },
        }
    }

    #[view]
    fn field(&self, name: &str, field: Field) -> View<Act> {
        Column {
            gap: style::SMALL,
            name: Text(name, role = Label),
            value: TextField(
                name,
                value = self.text(field),
                on_change = Type(field),
                on_submit = Submit(field),
            ),
        }
    }

    #[view]
    fn transport(&self) -> View<Act> {
        let document = self.document();
        let seconds = self.frame / document.fps() as f32;
        let ease = self.key.and_then(|(property, frame)| {
            let key = self.object()?.track(property).key(frame)?;
            Some(match key.ease {
                Ease::Smooth => "Smooth",
                Ease::Linear => "Linear",
                Ease::Hold => "Hold",
            })
        });
        Row {
            gap: style::BAR,
            padding: style::BAR,
            align: Center,
            style: PANEL,
            play: Button(if self.playing { "Stop" } else { "Play" }, on_press = Play),
            start: Button("To start", variant = Quiet, on_press = Start),
            key_all: Button(
                "Key all",
                variant = Quiet,
                enabled = self.selected.is_some(),
                on_press = KeyAll,
            ),
            ease: if let Some(ease) = ease {
                Button("Ease: {ease}", variant = Quiet, on_press = NextEase)
            },
            time: Text(
                "Frame {self.on_frame()} of {document.last_frame()}  ·  {seconds:.2}s",
                role = Caption,
            ),
        }
    }

    #[view]
    fn timeline_panel(&self) -> View<Act> {
        let shown = timeline::Shown {
            last: self.document().last_frame(),
            frame: self.frame,
            object: self.object().cloned(),
            key: self.key,
        };
        Canvas(
            "Timeline",
            height = Size::Px(timeline::HEIGHT),
            draw = move |world, canvas, size| timeline::draw(world, canvas, size, &shown),
            on_pointer = Timeline,
        )
    }

    fn has_key(&self, property: Property) -> bool {
        let frame = self.on_frame();
        self.object()
            .is_some_and(|o| o.track(property).key(frame).is_some())
    }
}
