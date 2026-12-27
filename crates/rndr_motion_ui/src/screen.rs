//! What the editor looks like.

use rndr_kit::{view, Size, Style, UiConsumer, View};
use rndr_motion::glam::Vec3;
use rndr_motion::{Ease, Role, Shape, Tool};

use crate::editor::{
    shape_name, Act, Drag, Editor, Field, LightNumber, Mode, Pick, VideoNumber, PENS,
};
use crate::pieces::read_color;
use crate::pieces::Piece;
use crate::{overlay, palette, style, sun, timeline, VIEWPORT_EFFECT};

const TOOLS: [(&str, Mode); 5] = [
    ("Move", Mode::Handles(Tool::Move)),
    ("Rotate", Mode::Handles(Tool::Rotate)),
    ("Scale", Mode::Handles(Tool::Scale)),
    ("Pose", Mode::Pose),
    ("Draw", Mode::Draw),
];
const LIGHT: [(&str, LightNumber); 5] = [
    ("Around", LightNumber::Around),
    ("Up", LightNumber::Up),
    ("Strength", LightNumber::Strength),
    ("Fill", LightNumber::Fill),
    ("Softness", LightNumber::Softness),
];
const VIDEO: [(&str, VideoNumber); 4] = [
    ("Length (seconds)", VideoNumber::Length),
    ("Frames a second", VideoNumber::FrameRate),
    ("Width", VideoNumber::Width),
    ("Height", VideoNumber::Height),
];
const SIZES: [[(&str, [u32; 2]); 2]; 2] = [
    [("1080p", [1920, 1080]), ("4K", [3840, 2160])],
    [("Square", [1080, 1080]), ("Portrait", [1080, 1920])],
];
const AXES: [&str; 3] = ["X", "Y", "Z"];
/// Places for a joint, as [`rndr_motion::Object::joint`] has them.
const JOINTS: [(&str, Vec3); 3] = [
    ("Top", Vec3::new(0.0, 0.5, 0.0)),
    ("Middle", Vec3::ZERO),
    ("Bottom", Vec3::new(0.0, -0.5, 0.0)),
];

/// What the keyboard and the pointer do, for when nothing is selected.
const HINTS: [(&str, &str); 15] = [
    ("Shift click", "select several"),
    ("Shift drag", "select in a box"),
    (ALL_KEY, "select all"),
    (COPY_KEY, "copy, paste"),
    (DUPLICATE_KEY, "duplicate"),
    ("Alt drag arrow", "pull off a copy"),
    (HOLD_KEY, "snap, or don't"),
    ("G  R  S", "move, rotate, scale"),
    ("T", "drop on what is under"),
    ("N", "snap on or off"),
    ("F", "look at it"),
    ("K", "add keys"),
    ("Delete", "delete"),
    ("Space", "play the timeline"),
    ("Right drag", "slide the view"),
];
#[cfg(target_os = "macos")]
const DUPLICATE_KEY: &str = "Cmd D";
#[cfg(not(target_os = "macos"))]
const DUPLICATE_KEY: &str = "Ctrl D";
#[cfg(target_os = "macos")]
const ALL_KEY: &str = "Cmd A";
#[cfg(not(target_os = "macos"))]
const ALL_KEY: &str = "Ctrl A";
#[cfg(target_os = "macos")]
const COPY_KEY: &str = "Cmd C, V";
#[cfg(not(target_os = "macos"))]
const COPY_KEY: &str = "Ctrl C, V";
#[cfg(target_os = "macos")]
const HOLD_KEY: &str = "Hold Cmd";
#[cfg(not(target_os = "macos"))]
const HOLD_KEY: &str = "Hold Ctrl";

const PANEL: Style = Style::new().fill(rndr_kit::Token::Navigation);

impl UiConsumer for Editor {
    type Action = Act;

    fn view(&self) -> View<Act> {
        if self.is_in_play_mode() {
            self.play_screen()
        } else {
            self.edit_screen()
        }
    }

    fn handle(&mut self, action: Act) {
        self.act(action);
    }
}

impl Editor {
    #[view]
    fn edit_screen(&self) -> View<Act> {
        Column {
            instant: self.returned,
            height: Fill,
            align: Stretch,
            style: Style { fill: Canvas },
            toolbar: self.toolbar(),
            told: if let Some(told) = &self.told {
                Row {
                    gap: style::PANEL,
                    padding: style::PANEL,
                    align: Center,
                    style: PANEL,
                    what: Text(told, role = Label),
                    close: Button("OK", on_press = Heard),
                }
            },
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

    #[view]
    fn toolbar(&self) -> View<Act> {
        Row {
            gap: style::BAR,
            padding: style::BAR,
            align: Center,
            style: PANEL,
            add: Row {
                gap: style::TIGHT,
                width: Hug,
                align: Center,
                label: Row {
                    width: 30,
                    name: Text("Add", role = Caption),
                },
                shape: for shape in Shape::ALL {
                    Button(
                        shape_name(shape),
                        key = shape_name(shape),
                        variant = Quiet,
                        on_press = Act::Add(shape),
                    )
                },
                figure: Button("Figure", variant = Quiet, on_press = AddFigure),
                import: Button("Import", variant = Quiet, on_press = Import),
            },
            tools: Row {
                gap: style::TIGHT,
                width: Hug,
                align: Center,
                tool: for (name, mode) in TOOLS {
                    Button(
                        name,
                        key = name,
                        variant = if self.mode.is_under(mode) {
                            Secondary
                        } else {
                            Quiet
                        },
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
            export: Button(
                if self.export.is_some() {
                    "Cancel export"
                } else {
                    "Export"
                },
                variant = Quiet,
                on_press = Export,
            ),
            // However long a message is, the bar stays as it is.
            message: Row {
                height: 34,
                align: Center,
                status: Text(self.status(), role = Caption),
            },
        }
    }

    #[view]
    fn objects(&self) -> View<Act> {
        Column {
            width: 184,
            height: Fill,
            scroll: true,
            padding: style::PANEL,
            gap: style::TIGHT,
            style: PANEL,
            pieces: Button(
                if self.level.open {
                    "Hide pieces"
                } else {
                    "Pieces"
                },
                variant = if self.level.open { Secondary } else { Quiet },
                on_press = ShowPieces,
            ),
            piece: if self.level.open {
                self.pieces()
            },
            title: Text("Scene", role = Overline),
            light: Button(
                "Light",
                variant = if self.selected == Some(Pick::Light) {
                    Secondary
                } else {
                    Quiet
                },
                on_press = Select(Pick::Light),
            ),
            video: Button(
                "Video",
                variant = if self.selected == Some(Pick::Video) {
                    Secondary
                } else {
                    Quiet
                },
                on_press = Select(Pick::Video),
            ),
            camera: Button(
                "Camera",
                variant = if self.selected == Some(Pick::Camera) {
                    Secondary
                } else {
                    Quiet
                },
                on_press = Select(Pick::Camera),
            ),
            sounds: Button(
                "Sounds",
                variant = if self.selected == Some(Pick::Sounds) {
                    Secondary
                } else {
                    Quiet
                },
                on_press = Select(Pick::Sounds),
            ),
            list: for (object, depth) in self.listed() {
                Row {
                    key: object.id().0,
                    // Parts are further in than what they are attached to.
                    indent: Row {
                        width: Size::Px(depth as f32 * style::PANEL),
                    },
                    name: Button(
                        &object.name,
                        variant = if self.is_selected(object.id()) {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = Select(Pick::Object(object.id())),
                    ),
                }
            },
            empty: if self.document().objects().is_empty() {
                Text("Add a shape to begin.", role = Caption)
            },
        }
    }

    /// What a level is made of, two to a row.
    #[view]
    fn pieces(&self) -> View<Act> {
        Column {
            gap: style::TIGHT,
            rows: for (at, pieces) in Piece::ALL.chunks(2).enumerate() {
                Row {
                    key: at,
                    // The longest name is on the left.
                    piece: for (piece, width) in pieces.iter().copied().zip([91.0, 71.0]) {
                        Row {
                            key: piece.name(),
                            width: Size::Px(width),
                            add: Button(
                                piece.name(),
                                variant = Quiet,
                                on_press = Act::AddPiece(piece),
                            ),
                        }
                    },
                }
            },
        }
    }

    #[view]
    fn viewport_panel(&self) -> View<Act> {
        let camera = self.seen();
        let placed = self.handled();
        let tool = match self.mode {
            Mode::Handles(Tool::Rotate) if self.held_by().is_some() => None,
            Mode::Handles(tool) if !self.attaching => Some(tool),
            _ => None,
        };
        let active = self.held_axis().or(self.hover);
        // An outline under the pen gets in the way.
        let placed = placed.filter(|_| !self.is_drawing());
        let outlined = if self.is_drawing() {
            Vec::new()
        } else {
            self.outlined()
        };
        let band = match self.drag {
            Some(Drag::Band { from, to: Some(to) }) => Some([from, to]),
            _ => None,
        };
        // The editor's own view is only filmed when there is no camera.
        let through = self.through;
        let films = self.selected == Some(Pick::Video) && self.document().camera().is_none();
        let video = (through || films).then(|| self.document().size());
        Canvas(
            "Viewport",
            effect = VIEWPORT_EFFECT,
            animated = self.playing,
            draw = move |world, canvas, size| {
                let view = rndr_motion::View { camera, size };
                overlay::selection(world, canvas, view, &outlined);
                if let Some(placed) = &placed {
                    overlay::handles(world, canvas, view, placed, tool, active);
                }
                if let Some(band) = band {
                    overlay::band(world, canvas, band);
                }
                if let Some(video) = video {
                    overlay::frame(world, canvas, size, video, through);
                }
            },
            on_pointer = Viewport,
        )
    }

    #[view]
    fn inspector(&self) -> View<Act> {
        let drawn = self.object().is_some_and(|o| !o.drawings.is_empty());
        // The pen's settings take the place of the object's.
        let drawing = matches!(self.mode, Mode::Draw | Mode::Erase)
            && matches!(self.selected, None | Some(Pick::Object(_)));
        let object = self.object().is_some() && !drawing;
        let several = self.is_several();
        let one = object && !several;
        let bone = !several && self.object().is_some_and(|o| o.shape == Shape::Bone);
        let count = self.selection().len();
        Column {
            width: 268,
            height: Fill,
            instant: true,
            scroll: true,
            padding: style::PANEL,
            gap: style::PANEL,
            style: PANEL,
            // What can be done with an object takes the place of the title.
            title: if !object {
                Text("Inspector", role = Overline)
            },
            actions: if object {
                Row {
                    gap: style::SMALL,
                    duplicate: Button("Duplicate", variant = Quiet, on_press = Duplicate),
                    drop: Button("Drop", variant = Quiet, on_press = Drop),
                    delete: Button("Delete", variant = Quiet, on_press = Delete),
                }
            },
            pen: if drawing {
                self.pen()
            },
            empty: if self.selected.is_none() && !drawing {
                Text("Select something in the scene to edit it.", role = Caption)
            },
            sky: if self.selected == Some(Pick::Light) {
                self.sky()
            },
            hints: if self.selected.is_none() && !drawing {
                self.hints()
            },
            light: if self.selected == Some(Pick::Light) {
                self.light()
            },
            air: if self.selected == Some(Pick::Light) && self.document().sky().is_some() {
                self.air()
            },
            video: if self.selected == Some(Pick::Video) {
                self.video()
            },
            sounds: if self.selected == Some(Pick::Sounds) {
                self.sounds()
            },
            name: if one {
                self.field("Name", Field::Name)
            },
            several: if object && several {
                Column {
                    gap: style::SMALL,
                    count: Text("{count} selected", role = Label),
                    names: Text(self.names(), role = Caption),
                }
            },
            clips: if !drawing && !several && (self.is_character() || !self.clips().is_empty()) {
                self.animations()
            },
            face: if !drawing && !several && !self.morphs().is_empty() {
                self.face()
            },
            tall: if one && self.is_character() {
                self.field("Height", Field::Tall)
            },
            // A model has the colours it came with.
            color: if object && !bone {
                self.field("Color", Field::Color)
            },
            look: if object {
                self.surface()
            },
            property: for channel in self.channels() {
                if self.track(channel).is_some() && !drawing && !several {
                    Column {
                        key: timeline::name(channel),
                        gap: style::SMALL,
                        head: Row {
                            align: Center,
                            justify: SpaceBetween,
                            name: Text(timeline::name(channel), role = Label),
                            keyed: Button(
                                if self.has_key(channel) {
                                    "Remove key"
                                } else {
                                    "Add key"
                                },
                                variant = Quiet,
                                on_press = ToggleKey(channel),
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
                                        "{timeline::name(channel)} {name}",
                                        value = self.text(Field::Number(channel, axis)),
                                        width = 64,
                                        on_change = Type(Field::Number(channel, axis)),
                                        on_submit = Submit(Field::Number(channel, axis)),
                                    ),
                                }
                            },
                        },
                    }
                }
            },
            role: if object {
                self.role()
            },
            joint: if one {
                self.joint()
            },
            attached: if object {
                self.attached()
            },
            camera: if self.selected == Some(Pick::Camera) {
                self.camera_actions()
            },
            erase: if drawn {
                Button("Erase drawings", variant = Quiet, on_press = EraseDrawings)
            },
        }
    }

    #[view]
    fn hints(&self) -> View<Act> {
        Column {
            gap: style::BAR,
            hint: for (keys, does) in HINTS {
                Row {
                    key: keys,
                    keys: Row {
                        width: 92,
                        name: Text(keys, role = Label),
                    },
                    does: Text(does, role = Caption),
                }
            },
        }
    }

    #[view]
    fn pen(&self) -> View<Act> {
        let colors: Vec<_> = PENS.iter().filter_map(|c| read_color(c)).collect();
        let picked = self.pen;
        Column {
            gap: style::PANEL,
            tool: Row {
                gap: style::SMALL,
                draw: Button(
                    "Pen",
                    variant = if self.mode == Mode::Draw {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = Act::Mode(Mode::Draw),
                ),
                erase: Button(
                    "Eraser",
                    variant = if self.mode == Mode::Erase {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = Act::Mode(Mode::Erase),
                ),
            },
            swatches: Canvas(
                "Pen colors",
                height = Size::Px(palette::height(PENS.len())),
                draw = move |world, canvas, _| palette::draw(world, canvas, &colors, picked),
                on_pointer = Swatch,
            ),
            color: self.field("Pen color", Field::PenColor),
            size: Row {
                align: Center,
                justify: SpaceBetween,
                name: Text("Pen width", role = Label),
                value: TextField(
                    "Pen width",
                    value = self.text(Field::PenWidth),
                    width = 84,
                    on_change = Type(Field::PenWidth),
                    on_submit = Submit(Field::PenWidth),
                ),
            },
            note: if self.mode == Mode::Erase {
                Text(
                    "The eraser removes every stroke it touches.",
                    role = Caption,
                )
            },
        }
    }

    /// What it is in play mode.
    #[view]
    fn role(&self) -> View<Act> {
        let own = self.own_role();
        Column {
            gap: style::SMALL,
            title: Text("In the game", role = Label),
            rows: for (at, roles) in Role::ALL.chunks(3).enumerate() {
                Row {
                    key: at,
                    gap: style::SMALL,
                    role: for role in roles.iter().copied() {
                        Button(
                            role.name(),
                            key = role.name(),
                            variant = if Some(role) == own { Secondary } else { Quiet },
                            on_press = Act::Role(role),
                        )
                    },
                }
            },
            does: if own.is_some() {
                Text(self.role_does(), role = Caption)
            },
        }
    }

    /// What the role of the selected object does, for someone who has never made a
    /// game.
    fn role_does(&self) -> &'static str {
        let document = self.document();
        let role = self.object().map(|o| document.role(o.id()));
        match role.unwrap_or_default() {
            Role::Solid => "In the way, and can be stood on.",
            Role::Scenery => "Only to look at. You walk through it.",
            Role::Loose => "Solid, and can be pushed around.",
            Role::Coin => {
                "Touch it to take it. The last one opens the doors, and wins when there is no goal."
            }
            Role::Danger => "Touching it costs one of 3 lives.",
            Role::Goal => "Reach it to win.",
            Role::Enemy => "Goes after you when it sees you, and a hit costs one of 3 lives. Punch it twice to beat it.",
            Role::Hero => "Played by someone. The next one is for the next player.",
            Role::Checkpoint => "After getting hurt, you go on from the last one.",
            Role::Door => {
                let mut objects = document.objects().iter();
                if objects.any(|o| document.role(o.id()) == Role::Coin) {
                    "Opens when all coins are taken."
                } else {
                    "Opens when all coins are taken. Add a coin first."
                }
            }
        }
    }

    #[view]
    fn animations(&self) -> View<Act> {
        Column {
            gap: style::SMALL,
            head: Row {
                align: Center,
                justify: SpaceBetween,
                title: Text("Animations", role = Label),
                borrow: if self.is_character() {
                    Button("From a file", variant = Quiet, on_press = Borrow)
                },
            },
            clip: for (clip, (name, seconds)) in self.clips().into_iter().enumerate() {
                Row {
                    key: clip,
                    align: Center,
                    justify: SpaceBetween,
                    name: Text("{name} · {seconds:.1} s", role = Caption),
                    add: Row {
                        width: Hug,
                        once: Button(
                            "Add",
                            variant = Quiet,
                            on_press = Act::Perform {
                                clip,
                                repeat: false,
                            },
                        ),
                        repeat: Button(
                            "Repeat",
                            variant = Quiet,
                            on_press = Act::Perform { clip, repeat: true },
                        ),
                    },
                }
            },
            note: if !self.clips().is_empty() {
                Text(
                    "Starts at the playhead. In the timeline, drag it to move it, an end to trim or repeat it, and over another to blend them.",
                    role = Caption,
                )
            },
        }
    }

    #[view]
    fn joint(&self) -> View<Act> {
        Column {
            gap: style::SMALL,
            head: Row {
                align: Center,
                justify: SpaceBetween,
                name: Text("Joint", role = Label),
                places: Row {
                    width: Hug,
                    place: for (name, joint) in JOINTS {
                        Button(
                            name,
                            key = name,
                            variant = Quiet,
                            on_press = Act::Joint(joint),
                        )
                    },
                },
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
                            "Joint {name}",
                            value = self.text(Field::Joint(axis)),
                            width = 64,
                            on_change = Type(Field::Joint(axis)),
                            on_submit = Submit(Field::Joint(axis)),
                        ),
                    }
                },
            },
        }
    }

    #[view]
    fn attached(&self) -> View<Act> {
        let several = self.is_several();
        let to = self.attached_to().filter(|_| !several);
        let object = self.object();
        let planted = object.is_some_and(|o| o.is_planted());
        let can_plant = !several && object.is_some_and(|o| self.document().can_plant(o.id()));
        Column {
            gap: style::SMALL,
            head: Row {
                align: Center,
                justify: SpaceBetween,
                name: Text(
                    match to {
                        None if several => String::from("Attach them all"),
                        Some(name) => format!("Attached to {name}"),
                        None => String::from("Not attached"),
                    },
                    role = Label,
                ),
                change: if to.is_some() {
                    Button("Detach", variant = Quiet, on_press = Detach)
                },
                attach: if to.is_none() {
                    Button("Attach", variant = Quiet, on_press = Attach)
                },
            },
            planted: if can_plant {
                Row {
                    align: Center,
                    justify: SpaceBetween,
                    name: Text(
                        if planted { "Planted" } else { "Not planted" },
                        role = Label,
                    ),
                    change: Button(
                        if planted { "Let go" } else { "Plant" },
                        variant = Quiet,
                        on_press = Act::Plant(!planted),
                    ),
                }
            },
            held: if let Some(end) = self.held_by().filter(|_| !several) {
                Text(
                    "{end} is planted, so this bends to reach it. Pose pulls it to a side.",
                    role = Caption,
                )
            },
            note: if self.attaching {
                Text(
                    "Click what it should move with, here or in the list. Escape cancels.",
                    role = Caption,
                )
            },
        }
    }

    #[view]
    fn camera_actions(&self) -> View<Act> {
        let made = self.document().camera().is_some();
        Column {
            gap: style::SMALL,
            note: if !made {
                Text(
                    "Export films the current view. Make a camera to film from a place of its own.",
                    role = Caption,
                )
            },
            place: Button(
                if made {
                    "Set from view"
                } else {
                    "Make from view"
                },
                variant = if made { Quiet } else { Primary },
                on_press = PlaceCamera,
            ),
            through: if made {
                Button(
                    "Look through",
                    variant = if self.through { Secondary } else { Quiet },
                    on_press = LookThrough,
                )
            },
            remove: if made {
                Button("Remove camera", variant = Quiet, on_press = RemoveCamera)
            },
        }
    }

    #[view]
    fn light(&self) -> View<Act> {
        let light = self.document().light();
        let yaw = self.seen().yaw;
        Column {
            gap: style::PANEL,
            aim: Column {
                gap: style::SMALL,
                name: Text("Direction", role = Label),
                pad: Canvas(
                    "Light direction",
                    height = Size::Px(sun::HEIGHT),
                    draw = move |world, canvas, size| {
                        sun::draw(world, canvas, size, light.angles(), light.color, yaw);
                    },
                    on_pointer = Aim,
                ),
            },
            number: for (name, which) in LIGHT {
                Row {
                    key: name,
                    align: Center,
                    justify: SpaceBetween,
                    name: Text(name, role = Label),
                    value: TextField(
                        "Light {name}",
                        value = self.text(Field::Light(which)),
                        width = 84,
                        on_change = Type(Field::Light(which)),
                        on_submit = Submit(Field::Light(which)),
                    ),
                }
            },
            color: self.field("Color", Field::Color),
            reset: if light != self.document().first_light() {
                Button("Reset light", variant = Quiet, on_press = ResetLight)
            },
        }
    }

    #[view]
    fn video(&self) -> View<Act> {
        Column {
            gap: style::PANEL,
            number: for (name, which) in VIDEO {
                Row {
                    key: name,
                    align: Center,
                    justify: SpaceBetween,
                    name: Text(name, role = Label),
                    value: TextField(
                        "Video {name}",
                        value = self.text(Field::Video(which)),
                        width = 84,
                        on_change = Type(Field::Video(which)),
                        on_submit = Submit(Field::Video(which)),
                    ),
                }
            },
            sizes: for (row, sizes) in SIZES.into_iter().enumerate() {
                Row {
                    key: row,
                    gap: style::SMALL,
                    size: for (name, size) in sizes {
                        Button(
                            name,
                            key = name,
                            variant = if self.document().size() == size {
                                Secondary
                            } else {
                                Quiet
                            },
                            on_press = Act::Size(size),
                        )
                    },
                }
            },
            note: Text(
                if self.document().camera().is_some() {
                    "Export films the camera. Look through it to see what fits."
                } else {
                    "Export films the current view at its full height. Shaded parts are left out."
                },
                role = Caption,
            ),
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
        let span = self.span();
        let zoomed = span != timeline::Span::all(document.last_frame());
        let ease = self.key.and_then(|(channel, frame)| {
            let key = self.track(channel)?.key(frame)?;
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
            mode: Button("Play mode", variant = Quiet, on_press = PlayMode),
            game: Button(
                "Export game",
                variant = Quiet,
                enabled = self.export.is_none(),
                on_press = ExportGame,
            ),
            start: Button("To start", variant = Quiet, on_press = Start),
            key_all: Button(
                "Key all",
                variant = Quiet,
                enabled = self.can_key(),
                on_press = KeyAll,
            ),
            ease: if let Some(ease) = ease {
                Button("Ease: {ease}", variant = Quiet, on_press = NextEase)
            },
            block: if self.block.is_some() {
                Button("Remove animation", variant = Quiet, on_press = RemoveBlock)
            },
            sound: if self.sound().is_none() {
                Button("Add sound", variant = Quiet, on_press = AddSound)
            },
            volume: if self.on_sound {
                Row {
                    width: Hug,
                    gap: style::SMALL,
                    align: Center,
                    label: Row {
                        width: 56,
                        name: Text("Volume %", role = Caption),
                    },
                    value: TextField(
                        "Volume",
                        value = self.text(Field::Volume),
                        width = 64,
                        on_change = Type(Field::Volume),
                        on_submit = Submit(Field::Volume),
                    ),
                    remove: Button("Remove sound", variant = Quiet, on_press = RemoveSound),
                }
            },
            time: Text(
                "Frame {self.on_frame()} of {document.last_frame()}  ·  {seconds:.2}s",
                role = Caption,
            ),
            zoom: Row {
                width: Fill,
                justify: End,
                gap: style::TIGHT,
                snap: Button(
                    if self.level.snaps {
                        "Snap on"
                    } else {
                        "Snap off"
                    },
                    variant = if self.level.snaps { Secondary } else { Quiet },
                    on_press = Snap,
                ),
                step: Button(
                    "Step {self.level.step}",
                    variant = Quiet,
                    on_press = NextStep,
                ),
                all: if zoomed {
                    Button("Show all", variant = Quiet, on_press = ShowAll)
                },
                out: Button(
                    "Zoom out",
                    variant = Quiet,
                    enabled = zoomed,
                    on_press = Zoom(2.0),
                ),
                closer: Button(
                    "Zoom in",
                    variant = Quiet,
                    enabled = !span.is_closest(),
                    on_press = Zoom(0.5),
                ),
            },
        }
    }

    #[view]
    fn timeline_panel(&self) -> View<Act> {
        let shown = timeline::Shown {
            last: self.document().last_frame(),
            span: self.span(),
            frame: self.frame,
            rows: self.rows(),
            key: self.key,
            strips: self.strips(),
            block: self.block,
            fps: self.document().fps(),
            sound: self.sound().cloned(),
            on_sound: self.on_sound,
        };
        Canvas(
            "Timeline",
            height = Size::Px(timeline::HEIGHT),
            draw = move |world, canvas, size| timeline::draw(world, canvas, size, &shown),
            on_pointer = Timeline,
        )
    }
}
