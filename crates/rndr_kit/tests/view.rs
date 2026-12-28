//! What `#[view]` accepts and the tree it makes.

use rndr_kit::{view, Cx, IntoKey, Key, Style, Token, UiComponent, UiConsumer, View};

// ---- A search screen: if, else, for, match, a component, interpolation ----

#[derive(Clone, Copy, Debug, PartialEq)]
struct RecordId(u64);
impl IntoKey for RecordId {
    fn into_key(self) -> Key {
        self.0.into_key()
    }
}

struct Record {
    id: RecordId,
    title: String,
}

enum Status {
    Loading,
    Ready,
    Failed(String),
}

struct SearchScreen {
    query: String,
    matches: Vec<Record>,
    status: Status,
    opened: Option<RecordId>,
}

#[derive(Clone, Debug, PartialEq)]
enum SearchAction {
    Query(String),
    Open(RecordId),
    Clear,
}

struct RecordRow<'a> {
    title: &'a str,
    on_press: SearchAction,
}
impl UiComponent for RecordRow<'_> {
    type Action = SearchAction;

    #[view]
    fn view(&self) -> View<SearchAction> {
        Row {
            title: Text(self.title),
            open: Button("Open", on_press = self.on_press.clone()),
        }
    }
}

impl UiConsumer for SearchScreen {
    type Action = SearchAction;

    #[view]
    fn view(&self) -> View<SearchAction> {
        Column {
            gap: 8,
            toolbar: Row {
                gap: 6,
                align: Center,
                query: TextField("Search records", value = &self.query, on_change = Query),
                clear: if !self.query.is_empty() {
                    Button("Clear", on_press = Clear)
                },
            },
            body: if self.matches.is_empty() {
                Text("Nothing matches {self.query:?}", role = Secondary)
            } else {
                Column {
                    rows: for r in &self.matches {
                        RecordRow {
                            key: r.id,
                            title: &r.title,
                            on_press: Open(r.id),
                        }
                    },
                }
            },
            status: match &self.status {
                Status::Loading => Text("Loading", role = Caption),
                Status::Ready => {}
                Status::Failed(why) => Text("Failed: {why}", role = Caption),
            },
        }
    }

    fn handle(&mut self, action: SearchAction, _: &mut Cx<Self>) {
        match action {
            SearchAction::Query(text) => {
                self.matches.retain(|r| r.title.contains(&text));
                self.query = text;
            }
            SearchAction::Open(id) => self.opened = Some(id),
            SearchAction::Clear => self.query.clear(),
        }
    }
}

fn search() -> SearchScreen {
    let record = |id, title: &str| Record {
        id: RecordId(id),
        title: title.into(),
    };
    SearchScreen {
        query: String::new(),
        matches: vec![record(7, "Lease"), record(9, "Invoice")],
        status: Status::Loading,
        opened: None,
    }
}

#[test]
fn a_screen_reads_as_the_tree_it_was_written_as() {
    assert_eq!(
        search().view().outline(),
        "\
Column gap=8
  toolbar: Row gap=6 align=Center
    query: TextField \"Search records\" value=\"\" [on_change]
  body: Column
    rows:
      [7] Row
        title: Text \"Lease\"
        open: Button \"Open\" [on_press]
      [9] Row
        title: Text \"Invoice\"
        open: Button \"Open\" [on_press]
  status: Text \"Loading\" role=Caption
"
    );
}

#[test]
fn events_go_through_handle_and_change_what_is_shown() {
    let mut screen = search();

    let open = screen.view().press("body/rows/9/open").unwrap();
    assert_eq!(open, SearchAction::Open(RecordId(9)));
    screen.handle(open, &mut Cx::new());
    assert_eq!(screen.opened, Some(RecordId(9)));

    let typed = screen.view().input("toolbar/query", "zzz").unwrap();
    screen.handle(typed, &mut Cx::new());
    screen.status = Status::Ready;
    assert_eq!(
        screen.view().outline(),
        "\
Column gap=8
  toolbar: Row gap=6 align=Center
    query: TextField \"Search records\" value=\"zzz\" [on_change]
    clear: Button \"Clear\" [on_press]
  body: Text \"Nothing matches \\\"zzz\\\"\" role=Secondary
"
    );

    screen.handle(
        screen.view().press("toolbar/clear").unwrap(),
        &mut Cx::new(),
    );
    assert!(screen.view().find("toolbar/clear").is_none());

    screen.status = Status::Failed("offline".into());
    assert!(screen.view().outline().contains("Text \"Failed: offline\""));
}

// ---- The todo: per-row events that carry a value --------------------------

#[derive(Default)]
struct Todos {
    draft: String,
    items: Vec<Todo>,
    next: u32,
}
struct Todo {
    id: u32,
    title: String,
    done: bool,
}
#[derive(Clone, Debug, PartialEq)]
enum TodoAction {
    Draft(String),
    Add(String),
    Check(u32, bool),
    Remove(u32),
}

impl UiConsumer for Todos {
    type Action = TodoAction;

    #[view]
    fn view(&self) -> View<Self::Action> {
        let left = self.items.iter().filter(|t| !t.done).count();
        Column {
            gap: 12,
            title: Text("{left} left", role = Title),
            draft: TextField(
                "New todo",
                value = &self.draft,
                on_change = Draft,
                on_submit = Add,
            ),
            items: for todo in &self.items {
                Row {
                    key: todo.id,
                    gap: 8,
                    done: Checkbox(&todo.title, checked = todo.done, on_change = Check(todo.id)),
                    remove: Button("Remove", variant = Quiet, on_press = Remove(todo.id)),
                }
            },
        }
    }

    fn handle(&mut self, action: TodoAction, _: &mut Cx<Self>) {
        match action {
            TodoAction::Draft(text) => self.draft = text,
            TodoAction::Add(title) => {
                self.next += 1;
                self.items.push(Todo {
                    id: self.next,
                    title,
                    done: false,
                });
                self.draft.clear();
            }
            TodoAction::Check(id, done) => {
                for todo in self.items.iter_mut().filter(|t| t.id == id) {
                    todo.done = done;
                }
            }
            TodoAction::Remove(id) => self.items.retain(|t| t.id != id),
        }
    }
}

#[test]
fn a_todo_list_runs_without_a_window() {
    let mut app = Todos::default();
    app.handle(app.view().input("draft", "Mil").unwrap(), &mut Cx::new());
    assert_eq!(app.draft, "Mil");
    for title in ["Milk", "Eggs"] {
        app.handle(app.view().submit("draft", title).unwrap(), &mut Cx::new());
    }
    assert_eq!(app.draft, "");
    assert!(app.view().outline().contains("Text \"2 left\""));

    let check = app.view().check("items/2/done", true).unwrap();
    assert_eq!(check, TodoAction::Check(2, true));
    app.handle(check, &mut Cx::new());
    assert!(app.view().outline().contains("Text \"1 left\""));

    app.handle(app.view().press("items/1/remove").unwrap(), &mut Cx::new());
    assert!(app.view().find("items/1").is_none());
    assert!(app.view().find("items/2").is_some());
}

// ---- Everything an element accepts ----------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Act {
    Go,
    Say(String),
    Name { first: String },
    Flag(bool),
    Level(f64),
    Pick(u8),
    Choose(u32),
    Shift(rndr_kit::Move<u32>),
    Nest(rndr_kit::TreeMove<f64>),
    Day(rndr_kit::CalendarDate),
    Slot(rndr_kit::CalendarSlot),
    Moved(rndr_kit::EventMove<u32>),
    Span(rndr_kit::CalendarSpan),
    Tint(rndr_kit::Color),
    Took(Vec<std::path::PathBuf>),
    Look(rndr_kit::ZoomPan),
    Span2((f64, f64)),
}

/// Uses each prop in the macro's table. If one is missing from the builders
/// this stops compiling; if one is missing from the table it is an error too.
#[view]
fn every_prop() -> View<Act> {
    Column {
        gap: 1,
        padding: 2.5,
        align: Stretch,
        justify: SpaceBetween,
        width: 320,
        height: Fill,
        style: Style {
            fill: Raised,
            color: Text,
            size: 13,
            radius: 6,
            padding: 4,
            opacity: 0.5,
        },
        row: Row {
            gap: 1,
            padding: 2,
            align: End,
            justify: Center,
            width: Hug,
            height: 20,
            instant: true,
            style: Style { fill: Panel },
        },
        text: Text("t", role = Code, style = Style { size: 9 }),
        button: Button(
            "b",
            icon = Plus,
            variant = Primary,
            enabled = false,
            on_press = Go,
        ),
        field: TextField(
            "f",
            value = "v",
            placeholder = "p",
            width = 90,
            on_change = Say,
            on_submit = |first| Name { first },
        ),
        search_field: SearchField(
            "sf",
            value = "v",
            placeholder = "p",
            enabled = false,
            on_change = Say,
            on_submit = Say,
        ),
        search_find: FindBar(
            "fb",
            query = "q",
            placeholder = "p",
            matches = 3,
            current = 1,
            on_change = Say,
            on_next = Go,
            on_previous = Go,
            on_close = Go,
        ),
        search_multi: MultiSelect(
            "ms",
            options = [(1u32, "one"), (2, "two")],
            selected = [2],
            enabled = false,
            error = Some("e"),
            help = "h",
            on_change = |set: Vec<u32>| Choose(set.len() as u32),
        ),
        check: Checkbox("c", checked = true, enabled = false, on_change = Flag),
        list: Scroll {
            gap: 3,
            padding: 1,
            align: Center,
            justify: End,
            width: 200,
            height: 90,
            style: Style { fill: Panel },
        },
        switch: Switch("s", checked = true, enabled = true, on_change = Flag),
        slider: Slider(
            "l",
            value = 7,
            min = 0,
            max = 10,
            step = 0.5,
            enabled = true,
            show_label = false,
            on_change = Level,
            on_release = Go,
        ),
        canvas: Canvas(
            "d",
            draw = |_, _, _| {},
            effect = 3,
            animated = true,
            width = 40,
            height = Hug,
            on_pointer = |event| Flag(event.kind == rndr_kit::PointerKind::Press),
        ),
        input_range: Range(
            "Price",
            low = 20,
            high = 80,
            min = 10,
            max = 90,
            step = 5,
            enabled = false,
            on_change = Span2,
        ),
        input_month: MonthPicker(
            "Month",
            value = rndr_kit::CalendarDate::new(2026, 3, 9).unwrap(),
            enabled = true,
            width = 240,
            on_change = Day,
        ),
        select: Select(
            "p",
            options = [(1, "one"), (2, "two")],
            selected = 2,
            enabled = true,
            on_change = Pick,
        ),
        combo: ComboBox(
            "cb",
            options = [(1, "one"), (2, "two")],
            selected = 1,
            placeholder = "p",
            enabled = false,
            width = 200,
            help = "h",
            error = Some("e"),
            on_change = Pick,
            on_text = Say,
            on_submit = Say,
        ),
        radio: Radio(
            "r",
            options = [(1, "one"), (2, "two")],
            selected = 1,
            enabled = false,
            on_change = Pick,
        ),
        mode: Segmented(
            "m",
            options = [(1, "one")],
            selected = None,
            enabled = true,
            on_change = Pick,
        ),
        done: Progress("d", value = 0.5),
        busy: Progress("w", value = None::<f32>),
        spin: Spinner("s", size = 12),
        ring: ProgressRing("r", value = 0.5, size = 16),
        block: Skeleton(width = 40, height = 10),
        figure: RollingNumber("1,284", role = Title),
        flap: SplitFlap("12:{{30}}", cycle = true, cells = 6),
        card: FlipCard {
            flipped: true,
            axis: Vertical,
            front: Text("f"),
            back: Text("b"),
        },
        stack: Pages {
            transition: Iris,
            on_back: Go,
            list: for n in [1u8] {
                Page { key: n, title: "P" }
            },
        },
        notes: TextArea(
            "n",
            value = "v",
            placeholder = "p",
            min_lines = 2,
            max_lines = 4,
            on_change = Say,
        ),
        pages: Tabs {
            label: "Pages",
            selected: 2u8,
            enabled: true,
            on_select: Pick,
            one: Tab {
                label: "One",
                value: 1u8,
                gap: 2,
                padding: 3,
                a: Text("a"),
            },
            two: Tab {
                label: "Two",
                value: 2u8,
                b: Text("b"),
            },
        },
        faq: Accordion {
            single: true,
            ship: AccordionSection {
                title: "Ship",
                open: true,
                on_toggle: Flag,
                gap: 2,
                padding: 3,
                a: Text("a"),
            },
        },
        write: Composer(
            "Message",
            value = "v",
            placeholder = "p",
            enabled = false,
            on_change = Say,
            on_submit = Say,
        ),
        ask: Dialog {
            title: "Sure?",
            on_close: Pick(9),
            gap: 4,
            ok: Text("ok"),
        },
        surface_card: Card {
            title: "Sales",
            width: 120,
            gap: 4,
            n: Text("9"),
        },
        surface_callout: Callout {
            tone: Danger,
            title: "Stop",
            text: "Why",
            on_dismiss: Pick(8),
            gap: 2,
        },
        surface_sheet: Sheet {
            title: "More",
            open: true,
            on_close: Pick(7),
            edge: Left,
            size: 200,
            gap: 6,
            x: Text("x"),
        },
        surface_bar: Toolbar {
            label: "Tools",
            add: IconButton(
                Plus,
                label = "Add",
                variant = Primary,
                tooltip = "Add one",
                enabled = false,
                keys = "Mod+Shift+A",
                on_press = Pick(6),
            ),
        },
        count: NumberField(
            "c",
            value = 2,
            min = 1,
            max = 9,
            step = 2,
            enabled = true,
            on_change = Level,
        ),
        more: Menu {
            label: "More",
            enabled: true,
            tooltip: "Other things",
            head: Text("Group"),
            go: MenuItem(
                "Go",
                shortcut = "G",
                checked = true,
                enabled = true,
                danger = true,
                on_pick = Pick(3),
                keys = "Alt+G",
            ),
            sep: Divider,
            sub: Menu {
                label: "Sub",
                deep: MenuItem("Deep", on_pick = Pick(4)),
            },
        },
        tip: Button(
            "Tip",
            tooltip = "Says more",
            keys = "Mod+T",
            on_press = Pick(5),
        ),
        keys: Shortcut("Mod+K", enabled = true, on_press = Pick(7)),
        settings_section: SettingsSection {
            title: "General",
            detail: "D",
            gap: 8,
            settings_row: SettingsRow {
                title: "Sync",
                detail: "Everywhere",
                control: Switch("Sync", checked = true, on_change = Flag),
            },
            settings_nav: NavigationRow("More", value = "On", enabled = false, on_press = Go),
            settings_keys: ShortcutRecorder(
                "Search",
                keys = "Mod+J",
                enabled = false,
                on_change = Say,
                on_clear = Go,
            ),
        },
        toast: Toast(
            "Saved",
            undo = "Undo",
            seconds = 2,
            on_undo = Pick(8),
            on_close = Pick(9),
        ),
        context: ContextMenu {
            enabled: true,
            here: MenuItem("Here", on_pick = Pick(6)),
        },
        line: Divider,
        pic: Image(b"..", width = 20, height = 10, radius = 5, label = "A dot"),
        tag: Badge("New", tone = Success),
        chord: Keybind("Mod+K"),
        peek: HoverCard {
            label: "More",
            width: 200,
            target: Text("Here"),
            card: Text("There"),
        },
        space: Spacer(size = 6),
        push: Spacer,
        many: List {
            label: "Many",
            empty: "None",
            row_height: 24,
            width: 100,
            height: 200,
            selected: Some(2),
            on_select: Choose,
            on_activate: Choose,
            on_move: Shift,
            rows: for n in [1u32, 2] {
                Text("{n}", key = n)
            },
        },
        nav: Sidebar {
            title: "Mail",
            width: 200,
            selected: 1u32,
            on_select: Choose,
            inbox: SidebarItem("Inbox", value = 1u32, icon = Mail),
            folders: SidebarSection {
                title: "Folders",
                work: SidebarItem("Work", value = 2u32),
                tags: for n in [3u32] {
                    SidebarItem("Tag {n}", key = n, value = n)
                },
            },
            settings: SidebarItem("Settings", value = 9u32, icon = Settings, pinned = true),
        },
        bar: MenuBar {
            file: Menu {
                label: "File",
                open: MenuItem("Open", keys = "Mod+O", on_pick = Go),
            },
        },
        code: CodeEditor(
            "Code",
            value = "fn x() {{}}",
            readonly = true,
            gutter = false,
            width = 200,
            height = 100,
            on_change = Say,
        ),
        changes: Diff(
            "Changes",
            before = "a\nb",
            after = "a\nc\nd",
            context = 2,
            empty = "Same",
        ),
        date: DatePicker(
            "When",
            selected = rndr_kit::CalendarDate::new(2026, 12, 25),
            today = rndr_kit::CalendarDate::new(2026, 12, 24),
            marked = rndr_kit::CalendarDate::new(2026, 12, 31),
            enabled = false,
            width = 300,
            on_select = Day,
        ),
        month: MonthView {
            label: "Plans",
            month: rndr_kit::CalendarDate::new(2026, 11, 2),
            selected: rndr_kit::CalendarDate::new(2026, 12, 25),
            today: rndr_kit::CalendarDate::new(2026, 12, 24),
            enabled: false,
            height: 400,
            on_select: Choose,
            on_day: Day,
            on_more: Day,
            on_navigate: Day,
            events: for n in [1u32] {
                CalendarEvent(
                    "Trip",
                    key = n,
                    day = rndr_kit::CalendarDate::new(2026, 12, 1).unwrap(),
                    last = rndr_kit::CalendarDate::new(2026, 12, 3).unwrap(),
                    start = 540,
                    end = 600,
                    time = "9 am",
                    fixed = true,
                )
            },
        },
        hours: HourGrid {
            label: "Days",
            first: rndr_kit::CalendarDate::new(2026, 12, 21),
            days: 3,
            now: 600,
            selected: rndr_kit::CalendarDate::new(2026, 12, 22),
            today: rndr_kit::CalendarDate::new(2026, 12, 22),
            enabled: true,
            height: 500,
            on_select: Choose,
            on_slot: Slot,
            on_move: Moved,
            on_create: Span,
            on_navigate: Day,
            events: for n in [2u32] {
                CalendarEvent(
                    "Call",
                    key = n,
                    day = rndr_kit::CalendarDate::new(2026, 12, 22).unwrap(),
                )
            },
        },
        tint: ColorPicker(
            "Tint",
            value = rndr_kit::Color::rgb(1.0, 0.0, 0.0),
            swatches = [rndr_kit::Color::rgb(0.0, 0.0, 1.0)],
            on_change = Tint,
            on_commit = Tint,
        ),
        accent: ColorWell(
            "Accent",
            value = rndr_kit::Color::rgb(0.0, 1.0, 0.0),
            on_commit = Tint,
        ),
        props: Inspector {
            label: "Props",
            object: 7,
            empty: "None",
            main: Group {
                label: "Main",
                title: TextProperty(
                    "Title",
                    value = "T",
                    max = 9,
                    description = "D",
                    error = Some("Bad"),
                    readonly = true,
                    enabled = false,
                    on_commit = Say,
                ),
                level: NumberProperty("Level", value = 2.0, min = 1, max = 3, on_commit = Level),
                on: BoolProperty("On", checked = true, on_commit = Flag),
            },
            pick: ChoiceProperty(
                "Pick",
                options = [(1u8, "One"), (2, "Two")],
                selected = 2,
                on_commit = Pick,
            ),
        },
        zoom: ImageZoom(
            rndr_kit::ImageId(9),
            label = "Photo",
            size = (1200, 800),
            view = rndr_kit::ZoomPan {
                zoom: 2.0,
                center: [0.5, 0.5],
            },
            max_zoom = 4,
            radius = 6,
            on_change = Look,
            on_commit = Look,
        ),
        face: Avatar(
            "Ana",
            size = 24,
            image = rndr_kit::ImageId(5),
            status = Busy,
        ),
        faces: Avatars {
            max: 2,
            size: 20,
            ana: Avatar("Ana"),
        },
        chat: Conversation {
            label: "Chat",
            names: true,
            max_width: 500,
            hi: Message(
                "Hi",
                own = true,
                sender = "Me",
                at = 5,
                day = "Today",
                time = "9:00",
            ),
        },
        docs: Workspace {
            label: "Docs",
            selected: Some(1u32),
            on_select: Choose,
            on_close: Choose,
            readme: Document {
                label: "Readme",
                icon: File,
                dirty: true,
                gap: 2,
                padding: 4,
                a: Text("a"),
            },
            rows: for id in [1u32] {
                Document {
                    key: id,
                    label: "One",
                    b: Text("b"),
                }
            },
        },
        drop: DropZone {
            accepts: ["png"],
            on_drop: Took,
            on_hover: Flag,
            gap: 4,
            padding: 8,
            align: Center,
            justify: Start,
            width: Fill,
            height: 80,
            style: Style { radius: 6 },
            hint: Text("Drop"),
        },
        outline: Tree {
            label: "Outline",
            selected: 2.0,
            on_select: Level,
            on_activate: Level,
            on_move: Nest,
            top: TreeBranch {
                label: "Top",
                value: 1.0,
                icon: Folder,
                badge: "2",
                open: true,
                leaf: TreeItem("Leaf", value = 2.0, enabled = false),
            },
            last: TreeItem("Last", value = 3.0, icon = File, badge = "x"),
        },
        commands: Palette {
            keys: "Mod+Shift+P",
            placeholder: "Do something",
            menus: false,
            back: MenuItem("Go back", keys = "Mod+[", on_pick = Go),
        },
        panes: Split {
            label: "Panes",
            ratio: 0.25,
            vertical: true,
            min: 80,
            on_resize: Level,
            top: Text("top"),
            bottom: Text("bottom"),
        },
    }
}

#[test]
fn every_prop_reaches_its_element() {
    let view = every_prop();
    assert_eq!(
        view.outline(),
        "\
Column gap=1 padding=2.5 align=Stretch justify=SpaceBetween width=Px(320.0) height=Fill \
fill=Raised color=Text size=13 radius=6 inset=4 opacity=0.5
  row: Row gap=1 padding=2 align=End justify=Center width=Hug height=Px(20.0) [instant] fill=Panel
  text: Text \"t\" role=Code size=9
  button: Button \"b\" icon=Plus variant=Primary [disabled] [on_press]
  field: TextField \"f\" value=\"v\" placeholder=\"p\" width=Px(90.0) [on_change] [on_submit]
  search_field: SearchField \"sf\" value=\"v\" placeholder=\"p\" [disabled] [on_change] [on_submit]
  search_find: FindBar \"fb\" query=\"q\" placeholder=\"p\" matches=3 current=1 [on_change] [on_next] [on_previous] [on_close]
  search_multi: MultiSelect \"ms\" options=[\"one\", \"two\"] selected=[\"two\"] [disabled] [on_change] error=\"e\"
  check: Checkbox \"c\" [checked] [disabled] [on_change]
  list: Scroll gap=3 padding=1 align=Center justify=End width=Px(200.0) height=Px(90.0) fill=Panel
  switch: Switch \"s\" [checked] [on_change]
  slider: Slider \"l\" value=7 range=0..=10 step=0.5 [label_hidden] [on_change] [on_release]
  canvas: Canvas \"d\" effect=3 width=Px(40.0) height=Hug [animated] [draw] [on_pointer]
  input_range: Range \"Price\" low=20 high=80 range=10..=90 step=5 [disabled] [on_change]
  input_month: MonthPicker \"Month\" value=2026-03 width=Px(240.0) [on_change]
  select: Select \"p\" options=[\"one\", \"two\"] selected=\"two\" [on_change]
  combo: ComboBox \"cb\" options=[\"one\", \"two\"] selected=\"one\" placeholder=\"p\" width=200 [disabled] [on_change] [on_text] [on_submit] error=\"e\"
  radio: Radio \"r\" options=[\"one\", \"two\"] selected=\"one\" [disabled] [on_change]
  mode: Segmented \"m\" options=[\"one\"] [on_change]
  done: Progress \"d\" value=0.5
  busy: Progress \"w\" busy
  spin: Spinner \"s\" size=12
  ring: ProgressRing \"r\" size=16 value=0.5
  block: Skeleton width=Px(40.0) height=10
  figure: RollingNumber \"1,284\" role=Title
  flap: SplitFlap \"12:{30}\" cells=6 [cycle]
  card: FlipCard axis=Vertical [flipped]
    front: Text \"f\"
    back: Text \"b\"
  stack: Pages transition=Iris [on_back]
    list:
      [1] Page \"P\"
  notes: TextArea \"n\" value=\"v\" placeholder=\"p\" lines=2..=4 [on_change]
  pages: Tabs \"Pages\" selected=1 [on_select]
    one: Tab \"One\" gap=2 padding=3
      a: Text \"a\"
    two: Tab \"Two\"
      b: Text \"b\"
  faq: Accordion [single]
    ship: AccordionSection \"Ship\" [open] [on_toggle] gap=2 padding=3
      a: Text \"a\"
  write: Composer \"Message\" value=\"v\" placeholder=\"p\" [disabled] [on_change] [on_submit]
  ask: Dialog \"Sure?\" gap=4 [on_close]
    ok: Text \"ok\"
  surface_card: Card \"Sales\" width=Px(120.0) gap=4
    n: Text \"9\"
  surface_callout: Callout \"Stop\" tone=Danger text=\"Why\" gap=2 [on_dismiss]
  surface_sheet: Sheet \"More\" [open] edge=Left size=200 gap=6 [on_close]
    x: Text \"x\"
  surface_bar: Toolbar \"Tools\"
    add: IconButton Plus \"Add\" variant=Primary tooltip=\"Add one\" keys=\"Mod+Shift+A\" [disabled] [on_press]
  count: NumberField \"c\" value=2 range=1..=9 step=2 [on_change]
  more: Menu \"More\" tooltip=\"Other things\"
    head: Text \"Group\"
    go: MenuItem \"Go\" shortcut=\"G\" keys=\"Alt+G\" [checked] [danger] [on_pick]
    sep: Divider
    sub: Menu \"Sub\"
      deep: MenuItem \"Deep\" [on_pick]
  tip: Button \"Tip\" [on_press] tooltip=\"Says more\" keys=\"Mod+T\"
  keys: Shortcut \"Mod+K\" [on_press]
  settings_section: SettingsSection \"General\" detail=\"D\" gap=8
    settings_row: SettingsRow \"Sync\" detail=\"Everywhere\"
      control: Switch \"Sync\" [checked] [on_change]
    settings_nav: NavigationRow \"More\" value=\"On\" [disabled] [on_press]
    settings_keys: ShortcutRecorder \"Search\" keys=\"Mod+J\" [disabled] [on_change] [on_clear]
  toast: Toast \"Saved\" undo=\"Undo\" seconds=2 [on_undo] [on_close]
  context: ContextMenu
    here: MenuItem \"Here\" [on_pick]
  line: Divider
  pic: Image 20x10 label=\"A dot\" radius=5
  tag: Badge \"New\" tone=Success
  chord: Keybind \"Mod+K\"
  peek: HoverCard \"More\" width=200
    target: Text \"Here\"
    card: Text \"There\"
  space: Spacer size=6
  push: Spacer
  many: List \"Many\" row_height=24 selected=2 [on_select] [on_activate] [on_move]
    rows:
      [1] Text \"1\"
      [2] Text \"2\"
  nav: Sidebar \"Mail\" width=200 selected=0 [on_select]
    inbox: SidebarItem \"Inbox\" icon=Mail
    folders: SidebarSection \"Folders\"
      work: SidebarItem \"Work\"
      tags:
        [3] SidebarItem \"Tag 3\"
    settings: SidebarItem \"Settings\" icon=Settings [pinned]
  bar: MenuBar
    file: Menu \"File\"
      open: MenuItem \"Open\" keys=\"Mod+O\" [on_pick]
  code: CodeEditor \"Code\" value=\"fn x() {}\" width=Px(200.0) height=Px(100.0) [readonly] gutter=false [on_change]
  changes: Diff \"Changes\" context=2 before=2L after=3L
  date: DatePicker \"When\" width=Px(300.0) selected=2026-12-25 today=2026-12-24 marked=1 [disabled] [on_select]
  month: MonthView \"Plans\" month=2026-11-02 height=Px(400.0) selected=2026-12-25 today=2026-12-24 [disabled] [on_select] [on_navigate] [on_day] [on_more]
    events:
      [1] CalendarEvent \"Trip\" day=2026-12-01 last=2026-12-03 start=540 end=600 time=\"9 am\" [fixed]
  hours: HourGrid \"Days\" days=3 first=2026-12-21 now=600 height=Px(500.0) selected=2026-12-22 today=2026-12-22 [on_select] [on_navigate] [on_slot] [on_move] [on_create]
    events:
      [2] CalendarEvent \"Call\" day=2026-12-22
  tint: ColorPicker \"Tint\" value=#FF0000 swatches=1 [on_change] [on_commit]
  accent: ColorWell \"Accent\" value=#00FF00 [on_commit]
  props: Inspector \"Props\" object=7
    main: Group \"Main\"
      title: TextProperty \"Title\" value=\"T\" max=9 error=\"Bad\" [readonly] [disabled] [on_commit]
      level: NumberProperty \"Level\" value=2 min=1 max=3 [on_commit]
      on: BoolProperty \"On\" [checked] [on_commit]
    pick: ChoiceProperty \"Pick\" options=2 selected=\"Two\" [on_commit]
  zoom: ImageZoom \"Photo\" size=1200x800 zoom=2 center=[0.5, 0.5] max_zoom=4 [on_change] [on_commit]
  face: Avatar \"Ana\" size=24 status=Busy [image]
  faces: Avatars max=2 size=20
    ana: Avatar \"Ana\" size=32
  chat: Conversation \"Chat\" [names] max_width=500
    hi: Message \"Hi\" [own] sender=\"Me\" at=5 day=\"Today\" time=\"9:00\"
  docs: Workspace \"Docs\" selected=1 [on_select] [on_close]
    readme: Document \"Readme\" icon=File [dirty] gap=2 padding=4
      a: Text \"a\"
    rows:
      [1] Document \"One\"
        b: Text \"b\"
  drop: DropZone gap=4 padding=8 align=Center height=Px(80.0) radius=6 accepts=[\"png\"] [on_drop] [on_hover]
    hint: Text \"Drop\"
  outline: Tree \"Outline\" selected=1 [on_select] [on_activate] [on_move]
    top: TreeBranch \"Top\" icon=Folder badge=\"2\" [open]
      leaf: TreeItem \"Leaf\" [disabled]
    last: TreeItem \"Last\" icon=File badge=\"x\"
  commands: Palette keys=\"Mod+Shift+P\" placeholder=\"Do something\" menus=false
    back: MenuItem \"Go back\" keys=\"Mod+[\" [on_pick]
  panes: Split \"Panes\" ratio=0.25 [vertical] min=80 [on_resize]
    top: Text \"top\"
    bottom: Text \"bottom\"
"
    );
    assert_eq!(view.press("nav/inbox"), None, "already selected");
    assert_eq!(view.press("nav/folders/tags/3"), Some(Act::Choose(3)));
    assert_eq!(view.choose("nav", "Settings"), Some(Act::Choose(9)));
    assert_eq!(view.choose("nav", "Work"), Some(Act::Choose(2)));
    assert_eq!(view.choose("nav", "Nowhere"), None);
    assert_eq!(view.press("bar/file/open"), Some(Act::Go));
    assert_eq!(view.shortcut("Mod+O"), Some(Act::Go));
    assert_eq!(view.press("commands/back"), Some(Act::Go));
    assert_eq!(view.press("outline/last"), Some(Act::Level(3.0)));
    assert_eq!(view.press("outline/top"), Some(Act::Level(1.0)));
    assert_eq!(view.press("outline/top/leaf"), None, "disabled");
    assert_eq!(view.shortcut("Mod+["), Some(Act::Go));
    assert_eq!(view.slide("panes", 0.4), Some(Act::Level(0.4)));
    assert_eq!(view.slide("panes", 7.0), Some(Act::Level(1.0)), "clamped");
    assert_eq!(view.check("switch", false), Some(Act::Flag(false)));
    assert_eq!(view.slide("slider", 3.3), Some(Act::Level(3.5)), "snapped");
    assert_eq!(
        view.slide("slider", 99.0),
        Some(Act::Level(10.0)),
        "clamped"
    );
    assert_eq!(view.press("button"), None, "disabled");
    assert!(matches!(view.choose("mode", "one"), Some(Act::Pick(1))));
    assert!(view.choose("radio", "two").is_none(), "disabled");
    assert!(matches!(view.choose("pages", "One"), Some(Act::Pick(1))));
    assert!(view.choose("pages", "Two").is_none(), "already shown");
    assert_eq!(view.input("notes", "x"), Some(Act::Say("x".into())));
    assert!(matches!(view.press("more/go"), Some(Act::Pick(3))));
    assert!(matches!(view.press("more/sub/deep"), Some(Act::Pick(4))));
    assert!(
        view.press("more").is_none(),
        "a menu sends only what is picked"
    );
    assert!(matches!(view.press("context/here"), Some(Act::Pick(6))));
    assert!(matches!(view.press("toast/undo"), Some(Act::Pick(8))));
    assert!(matches!(view.close("toast"), Some(Act::Pick(9))));
    assert!(matches!(view.shortcut("Mod+T"), Some(Act::Pick(5))));
    assert!(
        matches!(view.shortcut("mod+k"), Some(Act::Pick(7))),
        "any case"
    );
    assert!(matches!(view.shortcut("Alt+G"), Some(Act::Pick(3))));
    assert!(view.shortcut("Mod+Q").is_none());
    assert!(view.shortcut("q").is_none(), "not valid keys");
    assert!(matches!(view.close("ask"), Some(Act::Pick(9))));
    assert_eq!(view.check("check", false), None, "disabled");
    assert_eq!(view.input("field", "x"), Some(Act::Say("x".into())));
    let first = "x".into();
    assert_eq!(view.submit("field", "x"), Some(Act::Name { first }));
}

// ---- Where Rust shows through ---------------------------------------------

const QUIET: Style = Style::new().color(Token::Secondary).size(13.0);

struct Section<A> {
    heading: &'static str,
    body: View<A>,
}
impl<A: Clone> UiComponent for Section<A> {
    type Action = A;

    #[view]
    fn view(&self) -> View<A> {
        Column {
            heading: Text(self.heading, role = Heading),
            body: self.body.clone(),
        }
    }
}

fn footer(year: u32) -> View<Act> {
    #[view]
    fn inner(year: u32) -> View<Act> {
        Text("© {year}")
    }
    inner(year)
}

#[view]
fn mixed(loud: bool, names: &[&str], limit: usize) -> View<Act> {
    // Values, conditions and statements are ordinary Rust.
    let shown = names.iter().take(limit);
    Column {
        gap: if loud { 16 } else { 4 },
        section: Section {
            heading: "Names",
            body: Column {
                names: for (i, name) in shown.enumerate() {
                    let label = name.to_uppercase();
                    if label != "SKIP" {
                        Text(
                            "{i + 1}. {label}",
                            key = *name,
                            style = [QUIET, Style { size: 11 }],
                        )
                    }
                },
            },
        },
        go: Button(
            if loud { "GO {limit}" } else { "go" },
            variant = if loud { Primary } else { Quiet },
            on_press = if loud { Say("hey".to_string()) } else { Go },
        ),
        json: Text(
            "{{\"n\": {limit:03}}}",
            style = if loud { QUIET } else { Style {} },
        ),
        extra: match limit {
            0 => (),
            n if n > 9 => Text("many"),
            _ => {
                if loud {
                    Text("few")
                }
            }
        },
        footer: footer(2026),
    }
}

#[test]
fn rust_expressions_work_in_every_position() {
    assert_eq!(
        mixed(true, &["ann", "skip", "bo", "cy"], 3).outline(),
        "\
Column gap=16
  section: Column
    heading: Text \"Names\" role=Heading
    body: Column
      names:
        [ann] Text \"1. ANN\" color=Secondary size=11
        [bo] Text \"3. BO\" color=Secondary size=11
  go: Button \"GO 3\" variant=Primary [on_press]
  json: Text \"{\\\"n\\\": 003}\" color=Secondary size=13
  extra: Text \"few\"
  footer: Text \"© 2026\"
"
    );
    let quiet = mixed(false, &[], 0);
    assert!(quiet.find("extra").is_none());
    assert_eq!(quiet.press("go"), Some(Act::Go));
    assert_eq!(
        mixed(true, &[], 0).press("go"),
        Some(Act::Say("hey".into()))
    );
}

#[test]
fn keys_may_contain_the_path_separator() {
    #[view]
    fn files(paths: &[&str]) -> View<Act> {
        Column {
            files: for path in paths {
                Row {
                    key: *path,
                    open: Button("Open {path}", on_press = Say(path.to_string())),
                }
            },
        }
    }
    let view = files(&["src", "src/lib.rs"]);
    assert_eq!(
        view.press("files/src/lib.rs/open"),
        Some(Act::Say("src/lib.rs".into()))
    );
    assert_eq!(view.press("files/src/open"), Some(Act::Say("src".into())));
}
