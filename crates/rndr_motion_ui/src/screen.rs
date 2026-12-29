//! What the editor looks like.

use rndr_kit::{view, Cx, Icon, Size, Style, UiConsumer, View};
use rndr_motion::glam::Vec3;
use rndr_motion::{Ease, Property, Role, Shape, Tool};

use crate::editor::{
    Act, Channel, Drag, Editor, Extra, Field, Leave, LightNumber, Mode, Pick, VideoNumber, Work,
    PENS,
};
use crate::pieces::read_color;
use crate::{overlay, palette, style, sun, timeline, VIEWPORT_EFFECT};

/// What dragging does, with a picture and the key for it.
type ToolButton = (&'static str, Icon, &'static str, Mode);

const MOVE: ToolButton = ("Move", Icon::Hand, "G", Mode::Handles(Tool::Move));
const TURN: ToolButton = ("Turn", Icon::RefreshCw, "R", Mode::Handles(Tool::Rotate));
const SIZE: ToolButton = ("Size", Icon::Maximize2, "S", Mode::Handles(Tool::Scale));
const BUILDING: [ToolButton; 4] = [MOVE, TURN, SIZE, ("Draw", Icon::Pencil, "D", Mode::Draw)];
/// Changing the shape of what is there.
pub(crate) const MODELING: [ToolButton; 3] = [
    ("Push", Icon::ArrowUpRight, "U", Mode::Push),
    ("Bevel", Icon::PenTool, "B", Mode::Bevel),
    ("Sketch", Icon::PenLine, "C", Mode::Sketch),
];
const ANIMATING: [ToolButton; 4] = [MOVE, TURN, SIZE, ("Pose", Icon::User, "P", Mode::Pose)];
/// How a moment leaves for the next.
const EASES: [(&str, Ease, &str); 3] = [
    ("Smooth", Ease::Smooth, "Gentle at both ends"),
    ("Steady", Ease::Linear, "Always as fast"),
    ("Jump", Ease::Hold, "All at once"),
];
/// What belongs to the scene as a whole.
const SCENE: [(&str, Icon, Pick); 3] = [
    ("Sky and light", Icon::Sun, Pick::Light),
    ("Camera", Icon::Camera, Pick::Camera),
    ("Sounds", Icon::Music, Pick::Sounds),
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
pub(crate) const AXES: [&str; 3] = ["X", "Y", "Z"];
/// Places for a joint, as [`rndr_motion::Object::joint`] has them.
const JOINTS: [(&str, Vec3); 3] = [
    ("Top", Vec3::new(0.0, 0.5, 0.0)),
    ("Middle", Vec3::ZERO),
    ("Bottom", Vec3::new(0.0, -0.5, 0.0)),
];

/// What the keyboard and the pointer do.
pub(crate) const HINTS: [(&str, &str); 18] = [
    ("Drag a thing", "move it"),
    ("Drag beside", "turn the view"),
    ("Right drag", "slide the view"),
    ("Shift click", "select several"),
    ("Shift drag", "select in a box"),
    (ALL_KEY, "select all"),
    (COPY_KEY, "copy, paste"),
    (DUPLICATE_KEY, "duplicate"),
    ("Alt drag arrow", "pull off a copy"),
    (HOLD_KEY, "snap, or don't"),
    ("G  R  S", "move, turn, size"),
    ("U  B  C", "push, bevel, sketch"),
    ("T", "put down on what is under"),
    ("N", "snap on or off"),
    ("F", "look at it"),
    ("K", "add a moment"),
    ("Delete", "delete"),
    ("Space", "play the timeline"),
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
        } else if let Some(maker) = &self.maker {
            self.make_screen(maker)
        } else if let Some(huds) = &self.huds {
            self.hud_screen(huds)
        } else if let Some(who) = &self.someone {
            self.person_screen(who)
        } else if self.starting {
            self.start_screen()
        } else {
            self.edit_screen()
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        self.act(action);
    }
}

/// A role as the library calls it.
fn named(role: Role) -> &'static str {
    match role {
        Role::Hero => "Player",
        _ => role.name(),
    }
}

impl Editor {
    #[view]
    fn edit_screen(&self) -> View<Act> {
        let animates = self.work == Work::Animate;
        Column {
            instant: true,
            height: Fill,
            align: Stretch,
            style: Style { fill: Canvas },
            toolbar: self.toolbar(),
            leaving: if self.next.is_some() {
                self.leaving()
            },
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
                scene: self.side(),
                center: Column {
                    height: Fill,
                    align: Stretch,
                    tools: self.tools(),
                    viewport: self.viewport_panel(),
                },
                inspector: self.inspector(),
            },
            transport: if animates {
                self.transport()
            },
            timeline: if animates {
                self.timeline_panel()
            },
        }
    }

    #[view]
    fn leaving(&self) -> View<Act> {
        Row {
            gap: style::BAR,
            padding: style::BAR,
            align: Center,
            style: PANEL,
            ask: Text("Save the changes to {self.called()} first?", role = Label),
            save: Button(
                "Save",
                variant = Primary,
                on_press = Act::Leave(Leave::Save),
            ),
            discard: Button("Don't save", on_press = Act::Leave(Leave::Discard)),
            cancel: Button(
                "Cancel",
                variant = Quiet,
                on_press = Act::Leave(Leave::Stay),
            ),
        }
    }

    #[view]
    fn toolbar(&self) -> View<Act> {
        let can_save = self.is_changed() || self.is_typing();
        let still = self.is_still();
        let prints = self.prints();
        Row {
            gap: style::BAR,
            padding: style::BAR,
            align: Center,
            style: PANEL,
            file: Row {
                width: Hug,
                gap: style::TIGHT,
                new: IconButton(File, label = "New", on_press = New),
                open: IconButton(FolderOpen, label = "Open", on_press = Open),
            },
            save: IconButton(Save, label = "Save", enabled = can_save, on_press = Save),
            undo: IconButton(
                Undo2,
                label = "Undo",
                enabled = self.project.can_undo(),
                on_press = Undo,
            ),
            redo: IconButton(
                Redo2,
                label = "Redo",
                enabled = self.project.can_redo(),
                on_press = Redo,
            ),
            // However long a message is, the bar stays as it is.
            message: Row {
                height: 34,
                align: Center,
                status: Text(
                    if self.status().is_empty() {
                        self.called()
                    } else {
                        self.status()
                    },
                    role = Caption,
                ),
            },
            work: if !still {
                Row {
                    width: Hug,
                    gap: style::TIGHT,
                    build: Button(
                        "Build",
                        icon = Shapes,
                        tooltip = "Place things",
                        variant = if self.work == Work::Build {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = Act::Work(Work::Build),
                    ),
                    animate: Button(
                        "Animate",
                        icon = Clock,
                        tooltip = "Move them over time",
                        variant = if self.work == Work::Animate {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = Act::Work(Work::Animate),
                    ),
                }
            },
            right: Row {
                gap: style::BAR,
                justify: End,
                align: Center,
                keys: IconButton(
                    Info,
                    label = "Shortcuts",
                    variant = if self.shows_keys { Secondary } else { Quiet },
                    on_press = Act::Show(Extra::Keys),
                ),
                ready: if prints {
                    self.print_state()
                },
                print: if prints {
                    self.print_button()
                },
                keep: if self.models() {
                    Button(
                        "Save to My shapes",
                        icon = Shapes,
                        variant = Primary,
                        tooltip = "Then it is in every game",
                        enabled = !self.document().objects().is_empty(),
                        on_press = Act::KeepAll,
                    )
                },
                share: if !still {
                    Button(
                        "Share",
                        icon = Share2,
                        variant = if self.selected == Some(Pick::Video) {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = Select(Pick::Video),
                    )
                },
                hud: if !still {
                    Button(
                        "HUD",
                        icon = PanelLeft,
                        variant = Quiet,
                        tooltip = "What shows over the game",
                        on_press = Act::Hud,
                    )
                },
                play: if !still {
                    Button(
                        "Play",
                        icon = Play,
                        variant = Primary,
                        tooltip = "Try it as a game",
                        on_press = PlayMode,
                    )
                },
            },
        }
    }

    /// The library, and what is in the scene.
    #[view]
    fn side(&self) -> View<Act> {
        Column {
            width: 222,
            height: Fill,
            align: Stretch,
            style: PANEL,
            // Things are there all the time, so there is nothing to add for a moment.
            library: if self.work == Work::Build {
                Scroll {
                    height: 400,
                    padding: style::PANEL,
                    all: self.library(),
                }
            },
            objects: self.objects(),
        }
    }

    #[view]
    fn objects(&self) -> View<Act> {
        let scene = if self.is_still() { &[][..] } else { &SCENE[..] };
        Scroll {
            height: Fill,
            padding: style::PANEL,
            gap: style::TIGHT,
            title: Text(
                if self.models() {
                    "Parts"
                } else if self.prints() {
                    "On the bed"
                } else {
                    "In the scene"
                },
                role = Overline,
            ),
            all: for (name, icon, pick) in scene.iter().copied() {
                Row {
                    key: name,
                    pick: Button(
                        name,
                        icon = icon,
                        variant = if self.selected == Some(pick) {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = Select(pick),
                    ),
                }
            },
            list: for (object, depth, parts) in self.listed() {
                Row {
                    key: object.id().0,
                    align: Center,
                    // Parts are further in than what they are attached to.
                    indent: Row {
                        width: Size::Px(depth as f32 * style::PANEL),
                    },
                    name: Button(
                        &object.name,
                        icon = self.icon_of(object.id()),
                        variant = if self.is_selected(object.id()) {
                            Secondary
                        } else {
                            Quiet
                        },
                        on_press = Select(Pick::Object(object.id())),
                    ),
                    unfold: if let Some(open) = parts {
                        IconButton(
                            if open { ChevronDown } else { ChevronRight },
                            label = if open {
                                "Hide its parts"
                            } else {
                                "Show its parts"
                            },
                            on_press = Act::Unfold(object.id()),
                        )
                    },
                }
            },
        }
    }

    /// What dragging in the view does, and what can be done with what is selected.
    #[view]
    fn tools(&self) -> View<Act> {
        let tools = match self.work {
            Work::Build => BUILDING,
            Work::Animate => ANIMATING,
        };
        let prints = self.prints();
        // What is drawn on something isn't printed, nor modeled.
        let tools = &tools[..if self.is_still() { 3 } else { 4 }];
        // In a game they are with the object, so that there is room for all.
        let still = self.is_still();
        let more = if still { &MODELING[..] } else { &[] };
        let some = self.object().is_some();
        Row {
            gap: style::BAR,
            padding: style::SMALL,
            align: Center,
            style: Style { fill: Content },
            tool: for (name, icon, keys, mode) in tools.iter().chain(more).copied() {
                Button(
                    name,
                    key = name,
                    icon = icon,
                    tooltip = "Key {keys}",
                    variant = if self.mode.is_under(mode) {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = Act::Mode(mode),
                )
            },
            rest: Row {
                justify: End,
                align: Center,
                gap: style::TIGHT,
                holes: if prints {
                    self.holes_button()
                },
                view_mode: Button(
                    self.view_mode.name(),
                    icon = Eye,
                    tooltip = "Cycle viewport shading mode (Lit, Clay, Normals, Material, AO, Cascades, Wireframe, Unlit)",
                    variant = if self.view_mode == rndr_motion::ViewMode::Lit {
                        Quiet
                    } else {
                        Secondary
                    },
                    on_press = NextViewMode,
                ),
                ssr: Button(
                    "SSR",
                    tooltip = "Toggle screen-space reflections",
                    variant = if self.document().ssr_strength() > 0.0 {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = ToggleSsr,
                ),
                fog: Button(
                    "Fog",
                    tooltip = "Toggle exponential height fog & volumetric shafts",
                    variant = if self.document().fog().is_some() {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = ToggleFog,
                ),
                terrain: Button(
                    "Terrain",
                    tooltip = "Toggle procedural terrain & instanced foliage",
                    variant = if self.document().terrain().is_some() {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = ToggleTerrain,
                ),
                post: Button(
                    self.post_preset_name(),
                    tooltip = "Cycle cinematic post-processing preset (Off, Cinema, DoF, Vintage)",
                    variant = if !self.document().post().is_neutral() {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = CyclePost,
                ),
                material: Button(
                    self.selected_material_preset().name(),
                    tooltip = "Cycle procedural PBR material on selected object (Bare, Brick, Metal, Stone, Wood, Rust)",
                    enabled = self.can_cycle_material(),
                    variant = if self.selected_material_preset()
                        != crate::materials::MaterialPreset::None
                    {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = CycleMaterial,
                ),
                lights: Button(
                    self.lighting_rig_name(),
                    tooltip = "Cycle studio local lighting rig (Sun, 3-Point, Neon, Torch)",
                    variant = if !self.document().lights().is_empty() {
                        Secondary
                    } else {
                        Quiet
                    },
                    on_press = CycleLights,
                ),
                step: if self.level.snaps {
                    Button(
                        self.step_name(),
                        variant = Quiet,
                        tooltip = "Length of a step",
                        on_press = NextStep,
                    )
                },
                snap: if still {
                    IconButton(
                        Table,
                        label = "Move in steps",
                        tooltip = "Move in steps. Key N",
                        variant = if self.level.snaps { Secondary } else { Quiet },
                        on_press = Snap,
                    )
                } else {
                    Button(
                        if self.level.snaps {
                            "Snap on"
                        } else {
                            "Snap off"
                        },
                        icon = Table,
                        tooltip = "Move in steps. Key N",
                        variant = if self.level.snaps { Secondary } else { Quiet },
                        on_press = Snap,
                    )
                },
                look: if !still {
                    IconButton(
                        Eye,
                        label = "Look at it",
                        tooltip = "Look at it. Key F",
                        enabled = some,
                        on_press = Look,
                    )
                },
                drop: if !still {
                    IconButton(
                        ArrowDown,
                        label = "Put down on what is under it",
                        tooltip = "Put it down. Key T",
                        enabled = some,
                        on_press = Drop,
                    )
                },
                duplicate: IconButton(
                    Copy,
                    label = "Duplicate",
                    enabled = some,
                    on_press = Duplicate,
                ),
                delete: IconButton(
                    Trash2,
                    label = "Delete",
                    enabled = some || self.selected == Some(Pick::Camera),
                    on_press = Delete,
                ),
            },
        }
    }

    #[view]
    fn viewport_panel(&self) -> View<Act> {
        let camera = self.seen();
        let placed = self.handled();
        let tool = match self.mode {
            Mode::Handles(Tool::Rotate) if self.held_by().is_some() => None,
            Mode::Handles(tool) if !self.attaching && !self.shows_ribs() => Some(tool),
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
        let prints = self.prints();
        let marks = self.marks();
        let films = self.selected == Some(Pick::Video) && self.document().camera().is_none();
        let video = (through || films).then(|| self.document().size());
        Canvas(
            "Viewport",
            effect = VIEWPORT_EFFECT,
            animated = self.playing,
            draw = move |world, canvas, size| {
                let view = rndr_motion::View { camera, size };
                overlay::selection(world, canvas, view, &outlined);
                overlay::marks(world, canvas, view, &marks);
                if let Some(placed) = &placed {
                    overlay::handles(world, canvas, view, placed, tool, active, prints);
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
        // The pen's settings take the place of the object's.
        let drawing = matches!(self.mode, Mode::Draw | Mode::Erase)
            && matches!(self.selected, None | Some(Pick::Object(_)));
        let object = self.object().is_some() && !drawing && !self.shows_keys;
        // Without anything selected, this is about the scene.
        let prints = self.prints();
        let light =
            !self.is_still() && !drawing && matches!(self.selected, None | Some(Pick::Light));
        let shows = |pick| self.selected == Some(pick) && !self.shows_keys;
        Scroll {
            width: 268,
            height: Fill,
            instant: true,
            padding: style::PANEL,
            gap: style::GROUP,
            style: PANEL,
            hints: if self.shows_keys {
                self.hints()
            },
            print: if prints && !object && !self.shows_keys {
                self.print_panel()
            },
            pen: if drawing && !self.shows_keys {
                self.pen()
            },
            sky: if light && !self.shows_keys {
                self.sky()
            },
            light: if light && !self.shows_keys {
                self.light()
            },
            air: if light && self.shows_more && !self.shows_keys && self.document().sky().is_some()
            {
                self.air()
            },
            video: if shows(Pick::Video) {
                self.share()
            },
            sounds: if shows(Pick::Sounds) {
                self.sounds()
            },
            camera: if shows(Pick::Camera) {
                self.camera_actions()
            },
            object: if object {
                self.about()
            },
            property: for channel in self.channels() {
                if self.track(channel).is_some()
                    && !drawing
                    && !self.shows_keys
                    && !self.is_several()
                    && !(channel == Channel::Object(Property::Scale) && self.is_whole())
                {
                    Column {
                        key: timeline::name(channel),
                        set: self.numbers(channel),
                    }
                }
            },
            steps: if object && self.has_steps() && !self.is_still() {
                self.step_list()
            },
            look: if object && !prints && self.work == Work::Build {
                self.surface()
            },
            more: if object {
                self.more()
            },
        }
    }

    /// What there is to say about the selected objects, what is changed most first.
    #[view]
    fn about(&self) -> View<Act> {
        let builds = self.work == Work::Build;
        let several = self.is_several();
        let bone = !several && self.object().is_some_and(|o| o.shape == Shape::Bone);
        let count = self.selection().len();
        let prints = self.prints();
        let is_hole = prints && self.object().is_some_and(|o| o.hole);
        Column {
            gap: style::GROUP,
            name: if !several {
                TextField(
                    "Name",
                    value = self.text(Field::Name),
                    on_change = Type(Field::Name),
                    on_submit = Submit(Field::Name),
                )
            },
            several: if several {
                Column {
                    gap: style::SMALL,
                    count: Text("{count} selected", role = Label),
                    names: Text(self.names(), role = Caption),
                }
            },
            person: if builds && !several && self.is_character() {
                Button(
                    "Change this character",
                    icon = Pencil,
                    tooltip = "Body, clothes, bones and materials",
                    on_press = ChangePerson,
                )
            },
            role: if builds && !self.is_still() {
                self.role()
            },
            solid: if prints {
                self.solid_or_hole()
            },
            clips: if !builds && !several && (self.is_character() || !self.clips().is_empty()) {
                self.animations()
            },
            motions: if !builds && self.can_move() {
                self.motions()
            },
            face: if !several && !self.morphs().is_empty() {
                self.face()
            },
            // A model has the colours it came with.
            color: if builds && !bone && !is_hole {
                self.color()
            },
            steps: if self.is_still() && self.has_steps() {
                self.step_list()
            },
            tall: if builds && !several && self.is_character() {
                self.field("Height", Field::Tall)
            },
            shape: if builds
                && !several
                && self
                    .object()
                    .is_some_and(|o| o.form().is_some_and(|form| form.sketch().is_some()))
            {
                Button("Change its shape", icon = Pencil, on_press = ChangeShape)
            },
            keep: if builds && several && self.can_keep() {
                self.keep()
            },
        }
    }

    #[view]
    fn color(&self) -> View<Act> {
        let colors: Vec<_> = PENS.iter().filter_map(|c| read_color(c)).collect();
        let own = self.object().and_then(|o| self.color_of(o.id()));
        let own = own.unwrap_or(rndr_core::Color::WHITE);
        Column {
            gap: style::SMALL,
            head: Row {
                align: Center,
                justify: SpaceBetween,
                name: Text("Color", role = Label),
                value: TextField(
                    "Color",
                    value = self.text(Field::Color),
                    width = 84,
                    on_change = Type(Field::Color),
                    on_submit = Submit(Field::Color),
                ),
            },
            swatches: Canvas(
                "Colors",
                height = Size::Px(palette::height(PENS.len())),
                draw = move |world, canvas, _| palette::draw(world, canvas, &colors, own),
                on_pointer = Paint,
            ),
        }
    }

    /// The three numbers of a property.
    #[view]
    fn numbers(&self, channel: Channel) -> View<Act> {
        Column {
            gap: style::SMALL,
            head: Row {
                align: Center,
                justify: SpaceBetween,
                name: Text(self.channel_name(channel), role = Label),
                keyed: if self.work == Work::Animate {
                    self.key_button(channel)
                },
            },
            axes: Row {
                gap: style::SMALL,
                axis: for (name, axis) in self.axes() {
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

    /// Keeps something as it is at this moment, or doesn't any more.
    #[view]
    pub(crate) fn key_button(&self, channel: Channel) -> View<Act> {
        let has = self.has_key(channel);
        IconButton(
            if has { Check } else { Pin },
            label = if has {
                "Let go of it here"
            } else {
                "Hold it here"
            },
            variant = if has { Secondary } else { Quiet },
            on_press = ToggleKey(channel),
        )
    }

    /// Putting what is selected into the library.
    #[view]
    fn keep(&self) -> View<Act> {
        Column {
            gap: style::SMALL,
            name: self.field("Name in the library", Field::Keep),
            keep: Button("Save to My shapes", icon = Save, on_press = Keep),
        }
    }

    #[view]
    fn more_button(&self, open: bool) -> View<Act> {
        Button(
            "More",
            icon = if open { ChevronDown } else { ChevronRight },
            variant = Quiet,
            on_press = Act::Show(Extra::More),
        )
    }

    /// What is seldom changed.
    #[view]
    fn more(&self) -> View<Act> {
        let several = self.is_several();
        let drawn = self.object().is_some_and(|o| !o.drawings.is_empty());
        let open = self.shows_more || self.attaching;
        Column {
            gap: style::GROUP,
            open: self.more_button(open),
            attached: if open {
                self.attached()
            },
            joint: if open && !several && !self.is_still() {
                self.joint()
            },
            keep: if open && !several && self.work == Work::Build && self.can_keep() {
                self.keep()
            },
            erase: if open && drawn {
                Button("Erase drawings", variant = Quiet, on_press = EraseDrawings)
            },
        }
    }

    /// Making something of the scene for other people.
    #[view]
    fn share(&self) -> View<Act> {
        let is_busy = self.export.is_some();
        Column {
            gap: style::GROUP,
            game: Column {
                gap: style::SMALL,
                title: Text("As a game", role = Label),
                does: Text("Friends play it without this program.", role = Caption),
                make: Button(
                    "Make a game",
                    icon = Rocket,
                    enabled = !is_busy,
                    on_press = ExportGame,
                ),
            },
            film: Column {
                gap: style::SMALL,
                title: Text("As a video", role = Label),
                does: Text(
                    if self.document().camera().is_some() {
                        "What the camera films."
                    } else {
                        "What the view shows now, without the shaded parts."
                    },
                    role = Caption,
                ),
                make: Button(
                    if is_busy { "Cancel" } else { "Make a video" },
                    icon = if is_busy { CircleX } else { Camera },
                    on_press = Export,
                ),
            },
            set: self.video(),
        }
    }

    #[view]
    fn hints(&self) -> View<Act> {
        Column {
            gap: style::BAR,
            hint: for (keys, does) in self.key_hints() {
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
            title: Text("In the game it is", role = Label),
            rows: for (at, roles) in Role::ALL.chunks(3).enumerate() {
                Row {
                    key: at,
                    gap: style::SMALL,
                    role: for role in roles.iter().copied() {
                        Button(
                            named(role),
                            key = named(role),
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
            Role::Hero => "Played by you. The next one is for the next player.",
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
                    Button(
                        "From a file",
                        icon = Upload,
                        variant = Quiet,
                        on_press = Borrow,
                    )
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
                Text("They start where the timeline is.", role = Caption)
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
                    "A video shows the view as it is. A camera films from a place of its own.",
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
        let open = self.shows_more;
        Column {
            gap: style::PANEL,
            aim: Column {
                gap: style::SMALL,
                name: Text("Sun", role = Label),
                pad: Canvas(
                    "Light direction",
                    height = Size::Px(sun::HEIGHT),
                    draw = move |world, canvas, size| {
                        sun::draw(world, canvas, size, light.angles(), light.color, yaw);
                    },
                    on_pointer = Aim,
                ),
            },
            reset: if light != self.document().first_light() {
                Button("Reset light", variant = Quiet, on_press = ResetLight)
            },
            more: self.more_button(open),
            number: for (name, which) in LIGHT.into_iter().filter(|_| open) {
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
            color: if open {
                self.field("Color", Field::Color)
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
        let span = self.span();
        let zoomed = span != timeline::Span::all(document.last_frame());
        let seconds = self.frame / document.fps() as f32;
        let ease = self
            .key
            .and_then(|(channel, frame)| self.ease_of(channel, frame));
        Row {
            gap: style::BAR,
            padding: style::BAR,
            align: Center,
            style: PANEL,
            start: IconButton(ChevronsLeft, label = "To the start", on_press = Start),
            play: Button(
                if self.playing { "Stop" } else { "Watch" },
                icon = if self.playing { Pause } else { Play },
                tooltip = "Key Space",
                on_press = Play,
            ),
            time: Row {
                width: 54,
                now: Text("{seconds:.2} s", role = Label),
            },
            of: Row {
                width: Hug,
                gap: style::SMALL,
                align: Center,
                label: Row {
                    width: 14,
                    name: Text("of", role = Caption),
                },
                value: TextField(
                    "Length in seconds",
                    value = self.text(Field::Video(VideoNumber::Length)),
                    width = 56,
                    on_change = Type(Field::Video(VideoNumber::Length)),
                    on_submit = Submit(Field::Video(VideoNumber::Length)),
                ),
            },
            key_all: Button(
                "Add moment",
                icon = Plus,
                tooltip = "Hold it here. Key K",
                variant = Quiet,
                enabled = self.can_key(),
                on_press = KeyAll,
            ),
            sound: if self.sound().is_none() {
                Button(
                    "Add sound",
                    icon = Music,
                    variant = Quiet,
                    on_press = AddSound,
                )
            },
            ease: for (name, one, does) in EASES {
                if ease.is_some() {
                    Button(
                        name,
                        key = name,
                        tooltip = does,
                        variant = if ease == Some(one) { Secondary } else { Quiet },
                        on_press = Act::Ease(one),
                    )
                }
            },
            gone: if ease.is_some() {
                IconButton(Trash2, label = "Delete this moment", on_press = Delete)
            },
            block: if self.block.is_some() {
                IconButton(
                    Trash2,
                    label = "Delete this animation",
                    on_press = RemoveBlock,
                )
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
                    remove: IconButton(Trash2, label = "Delete the sound", on_press = RemoveSound),
                }
            },
            zoom: Row {
                width: Fill,
                justify: End,
                gap: style::TIGHT,
                details: Button(
                    "Details",
                    tooltip = "A row for each part",
                    variant = if self.shows_details { Secondary } else { Quiet },
                    on_press = Act::Show(Extra::Details),
                ),
                all: if zoomed {
                    Button("Show all", variant = Quiet, on_press = ShowAll)
                },
                out: IconButton(
                    Minus,
                    label = "Zoom out",
                    enabled = zoomed,
                    on_press = Zoom(2.0),
                ),
                closer: IconButton(
                    Plus,
                    label = "Zoom in",
                    enabled = !span.is_closest(),
                    on_press = Zoom(0.5),
                ),
            },
        }
    }

    #[view]
    fn timeline_panel(&self) -> View<Act> {
        let mut lanes = self.lanes();
        let count = lanes.len();
        let first = self.first_lane(count);
        let lanes: Vec<_> = lanes.drain(first..).take(timeline::LANES).collect();
        let shown = timeline::Shown {
            last: self.document().last_frame(),
            span: self.span(),
            frame: self.frame,
            more: [first > 0, first + lanes.len() < count],
            lanes,
            key: self.key,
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
