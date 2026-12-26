//! `Card`, `Callout`, `Sheet`, `Toolbar` and `IconButton`: what they show,
//! what they send, and what the kit keeps between views.

use rndr_core::motion::{self, Prop};
use rndr_core::{children_of, physics, Entity, Focus, Hidden, Label, Rect, Semantics, World};
use rndr_kit::{view, Cx, Feedback, Harness, SheetEdge, UiConsumer, View};

struct Board {
    revenue: u32,
    refreshed: u32,
    found: u32,
    warn: bool,
    closable: bool,
    filters: bool,
    closes: u32,
    edge: SheetEdge,
    third: bool,
    tone: Feedback,
}

#[derive(Clone, Debug, PartialEq)]
enum Act {
    Refresh,
    Find,
    Export,
    Filters,
    Close,
    Dismiss,
}

impl UiConsumer for Board {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            gap: 8,
            bar: Toolbar {
                label: "Dashboard",
                refresh: IconButton(
                    RefreshCw,
                    label = "Refresh",
                    keys = "Mod+R",
                    on_press = Refresh,
                ),
                find: IconButton(Search, label = "Find", on_press = Find),
                export: IconButton(
                    Download,
                    label = "Export",
                    enabled = false,
                    keys = "Mod+E",
                    on_press = Export,
                ),
                filters: IconButton(Filter, label = "Filters", on_press = Filters),
            },
            cards: Row {
                gap: 8,
                revenue: Card {
                    title: "Revenue",
                    figure: Text("${self.revenue}", role = Title),
                },
                users: Card {
                    title: "Users",
                    width: 200,
                    figure: Text("1,204", role = Title),
                    note: Text("this week"),
                },
                third: if self.third {
                    Card {
                        figure: Text("Untitled"),
                    }
                },
            },
            note: if self.warn {
                if self.closable {
                    Callout {
                        tone: self.tone,
                        title: "Disk almost full",
                        text: "Free some space to keep syncing.",
                        on_dismiss: Dismiss,
                    }
                } else {
                    Callout {
                        tone: self.tone,
                        title: "Disk almost full",
                        more: Text("It can't be dismissed."),
                    }
                }
            },
            filters: if self.closable {
                Sheet {
                    title: "Filters",
                    open: self.filters,
                    edge: self.edge,
                    size: 240,
                    on_close: Close,
                    unread: Text("Only unread"),
                }
            } else {
                Sheet {
                    title: "Filters",
                    open: self.filters,
                    edge: self.edge,
                    size: 240,
                    unread: Text("Only unread"),
                }
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Refresh => {
                self.refreshed += 1;
                self.revenue += 100;
            }
            Act::Find => self.found += 1,
            Act::Export => panic!("a disabled button sent its action"),
            Act::Filters => self.filters = true,
            Act::Close => {
                self.closes += 1;
                self.filters = false;
            }
            Act::Dismiss => self.warn = false,
        }
    }
}

fn board() -> Harness<Board> {
    let screen = Board {
        revenue: 48_200,
        refreshed: 0,
        found: 0,
        warn: true,
        closable: true,
        filters: false,
        closes: 0,
        edge: SheetEdge::Right,
        third: false,
        tone: Feedback::Warning,
    };
    let mut ui = Harness::build(screen, (720.0, 480.0), |_| {});
    ui.frame();
    ui
}

fn at(ui: &mut Harness<Board>, path: &str) -> Entity {
    rndr_kit::entity::<Board>(ui.app().world(), path).unwrap_or_else(|| panic!("no `{path}`"))
}

fn rect(ui: &mut Harness<Board>, path: &str) -> Rect {
    let entity = at(ui, path);
    *ui.app().world().get::<Rect>(entity).expect("laid out")
}

fn change(ui: &mut Harness<Board>, edit: impl FnOnce(&mut Board)) {
    rndr_kit::update::<Board, _>(ui.app().world_mut(), edit);
    ui.frame();
}

/// Every label at or under `entity`, in order.
fn labels(world: &World, entity: Entity) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(label) = world.get::<Label>(entity) {
        out.push(label.text.clone());
    }
    for child in children_of(world, entity) {
        out.extend(labels(world, child));
    }
    out
}

fn focused(ui: &mut Harness<Board>) -> Option<Entity> {
    ui.app().world().resource::<Focus>().and_then(|f| f.entity)
}

fn hidden(ui: &mut Harness<Board>, entity: Entity) -> bool {
    ui.app().world().has::<Hidden>(entity)
}

/// The sheet's resting place, or where it is going: 0 in, 1 out.
fn detent(ui: &mut Harness<Board>) -> Option<usize> {
    let sheet = at(ui, "filters");
    let world = ui.app().world();
    let snap = physics::snap_index(world, sheet)?;
    let offset = world.get::<physics::Draggable>(sheet)?.snaps[snap];
    // The closed detent is where it was laid out, with no offset.
    Some(usize::from(offset != [0.0, 0.0]))
}

/// How far the sheet has moved out from where it was laid out.
fn offset(ui: &mut Harness<Board>) -> [f32; 2] {
    let sheet = at(ui, "filters");
    let world = ui.app().world();
    [Prop::X, Prop::Y].map(|p| motion::value(world, sheet, p).unwrap_or(0.0))
}

/// Drag the sheet shut, as a flick toward its edge lands it.
fn drag_shut(ui: &mut Harness<Board>) {
    let sheet = at(ui, "filters");
    let world = ui.app().world();
    let snaps = &world.get::<physics::Draggable>(sheet).unwrap().snaps;
    let shut = snaps.iter().position(|s| *s == [0.0, 0.0]).unwrap();
    physics::snap_to(ui.app().world_mut(), sheet, shut);
    ui.frame();
}

fn within(world: &World, mut entity: Entity, ancestor: Entity) -> bool {
    loop {
        if entity == ancestor {
            return true;
        }
        match world.get::<rndr_core::Parent>(entity) {
            Some(parent) => entity = parent.entity,
            None => return false,
        }
    }
}

#[test]
fn icon_buttons_press_and_name_themselves_with_their_label() {
    let mut ui = board();
    ui.press("bar/refresh").unwrap();
    ui.press("bar/find").unwrap();
    ui.key("Mod+R").unwrap();
    assert_eq!(ui.screen().refreshed, 2);
    assert_eq!(ui.screen().found, 1);
    let error = ui.press("bar/export").unwrap_err();
    assert!(error.contains("disabled"), "{error}");
    // Its keys press nothing either; `Export` would panic in `handle`.
    ui.key("Mod+E").unwrap();

    let find = at(&mut ui, "bar/find");
    let host = at(&mut ui, "bar");
    let world = ui.app().world();
    let name = world.get::<Semantics>(find).and_then(|s| s.name.clone());
    assert_eq!(name.as_deref(), Some("Find"));
    let bar = children_of(world, host)[0];
    let name = world.get::<Semantics>(bar).and_then(|s| s.name.clone());
    assert_eq!(name.as_deref(), Some("Dashboard"));
}

#[test]
fn a_toolbar_is_one_row_as_wide_as_its_room() {
    let mut ui = board();
    ui.frame();
    let host = rect(&mut ui, "bar");
    let entity = at(&mut ui, "bar");
    let bar = children_of(ui.app().world(), entity)[0];
    let bar = *ui.app().world().get::<Rect>(bar).unwrap();
    assert!((bar.w - host.w).abs() < 0.5, "{bar:?} in {host:?}");
    assert!(host.w > 600.0, "{host:?}");
    let buttons: Vec<Rect> = ["refresh", "find", "export", "filters"]
        .map(|b| rect(&mut ui, &format!("bar/{b}")))
        .into();
    for pair in buttons.windows(2) {
        assert_eq!(pair[0].y, pair[1].y, "one row: {buttons:?}");
        assert!(pair[0].x + pair[0].w <= pair[1].x, "in order: {buttons:?}");
        assert!(pair[0].w < 80.0, "sized to the icon: {buttons:?}");
    }
}

#[test]
fn cards_show_their_title_and_children_and_keep_their_widgets() {
    let mut ui = board();
    let revenue = at(&mut ui, "cards/revenue");
    let figure = at(&mut ui, "cards/revenue/figure");
    let world = ui.app().world();
    assert_eq!(labels(world, revenue), ["Revenue", "$48200"]);
    let users = at(&mut ui, "cards/users");
    assert_eq!(
        labels(ui.app().world(), users),
        ["Users", "1,204", "this week"]
    );

    ui.press("bar/refresh").unwrap();
    assert_eq!(at(&mut ui, "cards/revenue"), revenue, "updated in place");
    assert_eq!(at(&mut ui, "cards/revenue/figure"), figure);
    assert_eq!(labels(ui.app().world(), revenue), ["Revenue", "$48300"]);

    ui.frame();
    assert_eq!(rect(&mut ui, "cards/users").w, 200.0, "its own width");
    let (first, second) = (rect(&mut ui, "cards/revenue"), rect(&mut ui, "cards/users"));
    assert_eq!(first.y, second.y, "side by side");
    assert!(first.w > second.w, "the rest of the row: {first:?}");

    change(&mut ui, |b| b.third = true);
    let third = at(&mut ui, "cards/third");
    assert_eq!(labels(ui.app().world(), third), ["", "Untitled"]);
}

#[test]
fn a_callout_says_its_tone_in_words_and_dismisses() {
    let mut ui = board();
    let note = at(&mut ui, "note");
    let text = labels(ui.app().world(), note);
    assert_eq!(text[0], "Warning: Disk almost full");
    assert!(text.contains(&"Free some space to keep syncing.".to_string()));

    change(&mut ui, |b| b.tone = Feedback::Danger);
    assert_eq!(at(&mut ui, "note"), note, "a new tone, the same callout");
    assert_eq!(
        labels(ui.app().world(), note)[0],
        "Danger: Disk almost full"
    );

    ui.press("note/dismiss").unwrap();
    assert!(!ui.screen().warn);
    assert!(ui.screen().view().find("note").is_none());
}

#[test]
fn a_callout_without_on_dismiss_has_no_close_button() {
    let mut ui = board();
    let button = at(&mut ui, "note/dismiss");
    change(&mut ui, |b| b.closable = false);
    assert!(!ui.app().world().is_alive(button), "its button went");
    assert!(rndr_kit::entity::<Board>(ui.app().world(), "note/dismiss").is_none());
    assert!(ui.press("note/dismiss").is_err());
    let note = at(&mut ui, "note");
    assert!(labels(ui.app().world(), note).contains(&"It can't be dismissed.".to_string()));
}

#[test]
fn a_sheet_opens_from_the_view_and_escape_asks_to_close_it() {
    let mut ui = board();
    let sheet = at(&mut ui, "filters");
    let backdrop = at(&mut ui, "filters/backdrop");
    assert!(hidden(&mut ui, sheet), "closed, it is out of the way");
    assert!(hidden(&mut ui, backdrop));
    assert!(ui.press("filters/backdrop").is_err());

    ui.press("bar/filters").unwrap();
    let opener = at(&mut ui, "bar/filters");
    assert!(!hidden(&mut ui, sheet));
    assert!(!hidden(&mut ui, backdrop));
    assert_eq!(detent(&mut ui), Some(1));
    let focus = focused(&mut ui).expect("focus");
    assert!(within(ui.app().world(), focus, sheet), "focus moved in");
    assert!(rndr_kit::entity::<Board>(ui.app().world(), "filters/unread").is_some());
    ui.wait(1000);
    let r = rect(&mut ui, "filters");
    assert_eq!((r.x, r.w), (720.0, 240.0), "laid out past the right edge");
    assert_eq!(offset(&mut ui), [-240.0, 0.0], "and moved out");

    ui.key("escape").unwrap();
    assert_eq!(ui.screen().closes, 1);
    assert!(!ui.screen().filters);
    assert_eq!(detent(&mut ui), Some(0), "sliding back in");
    assert!(hidden(&mut ui, backdrop));
    assert_eq!(focused(&mut ui), Some(opener), "focus came back");
    ui.wait(1000);
    assert!(hidden(&mut ui, sheet), "hidden once it is in");
    assert_eq!(at(&mut ui, "filters"), sheet, "the same sheet");

    // Escape with focus elsewhere is not the sheet's.
    ui.key("escape").unwrap();
    assert_eq!(ui.screen().closes, 1);
}

#[test]
fn the_backdrop_and_a_drag_shut_ask_to_close_it() {
    let mut ui = board();
    ui.press("bar/filters").unwrap();
    ui.press("filters/backdrop").unwrap();
    assert_eq!(ui.screen().closes, 1);
    assert!(!ui.screen().filters);

    ui.press("bar/filters").unwrap();
    assert_eq!(detent(&mut ui), Some(1));
    drag_shut(&mut ui);
    assert_eq!(ui.screen().closes, 2);
    assert!(!ui.screen().filters);
}

#[test]
fn without_on_close_a_sheet_stays_open_until_the_app_closes_it() {
    let mut ui = board();
    change(&mut ui, |b| {
        b.closable = false;
        b.filters = true;
    });
    assert_eq!(detent(&mut ui), Some(1));
    ui.key("escape").unwrap();
    assert!(ui.screen().filters);
    assert_eq!(detent(&mut ui), Some(1));
    assert!(
        ui.press("filters/backdrop").is_err(),
        "the backdrop sends nothing"
    );

    drag_shut(&mut ui);
    assert_eq!(detent(&mut ui), Some(1), "it goes back out");

    change(&mut ui, |b| b.filters = false);
    assert_eq!(detent(&mut ui), Some(0));
    assert_eq!(ui.screen().closes, 0);
}

#[test]
fn a_sheet_can_change_edge_and_size() {
    let mut ui = board();
    ui.press("bar/filters").unwrap();
    change(&mut ui, |b| b.edge = SheetEdge::Left);
    assert_eq!(detent(&mut ui), Some(1), "still out");
    assert!(rndr_kit::entity::<Board>(ui.app().world(), "filters/unread").is_some());
    ui.wait(1000);
    let r = rect(&mut ui, "filters");
    assert_eq!((r.x, r.w), (-240.0, 240.0), "laid out past the left edge");
    assert_eq!(offset(&mut ui), [240.0, 0.0], "and moved out");
    ui.key("escape").unwrap();
    assert_eq!(ui.screen().closes, 1, "focus went to the new sheet");

    change(&mut ui, |b| b.edge = SheetEdge::Bottom);
    ui.press("bar/filters").unwrap();
    ui.wait(1000);
    let r = rect(&mut ui, "filters");
    assert_eq!((r.y, r.h), (480.0, 240.0), "laid out under the bottom edge");
    assert_eq!(offset(&mut ui), [0.0, -240.0], "and moved up");
}

#[test]
fn views_press_and_close_without_a_window() {
    let mut ui = board();
    let view = ui.screen().view();
    assert_eq!(view.press("bar/find"), Some(Act::Find));
    assert_eq!(view.press("bar/export"), None, "disabled");
    assert_eq!(view.shortcut("Mod+R"), Some(Act::Refresh));
    assert_eq!(view.shortcut("Mod+E"), None, "disabled");
    assert_eq!(view.press("note/dismiss"), Some(Act::Dismiss));
    assert_eq!(view.close("note"), Some(Act::Dismiss));
    assert_eq!(view.press("filters/backdrop"), None, "closed");
    assert_eq!(view.close("filters"), None);
    ui.press("bar/filters").unwrap();
    let view = ui.screen().view();
    assert_eq!(view.press("filters/backdrop"), Some(Act::Close));
    assert_eq!(view.close("filters"), Some(Act::Close));
}

#[test]
fn problems_are_reported_at_their_path() {
    #[derive(Default)]
    struct Bad;
    impl UiConsumer for Bad {
        type Action = ();
        #[view]
        fn view(&self) -> View<()> {
            Column {
                height: Fill,
                nameless: IconButton(Plus, label = " "),
                untitled: Callout { body: Text("x") },
                sheet: Sheet { open: true },
            }
        }
        fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
    }
    let mut ui = Harness::new(Bad);
    let mut paths: Vec<String> = rndr_kit::problems::<Bad>(ui.app().world())
        .into_iter()
        .map(|p| p.path)
        .collect();
    paths.sort();
    assert_eq!(paths, ["nameless", "sheet", "untitled"]);
}

#[test]
fn escape_is_the_sheets_only_while_it_has_focus() {
    let mut ui = board();
    ui.press("bar/filters").unwrap();
    // Focus goes back to the page, as a click on it would take it.
    ui.press("bar/find").unwrap();
    ui.key("escape").unwrap();
    assert!(ui.screen().filters, "still open");
    assert_eq!(ui.screen().closes, 0);
    ui.press("filters/backdrop").unwrap();
    assert!(!ui.screen().filters);
}

/// A toolbar in a column `width` wide, `padding` in from the window.
struct Strip {
    width: f32,
}

impl UiConsumer for Strip {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        Column {
            padding: 16,
            side: Column {
                width: rndr_kit::Size::Px(self.width),
                bar: Toolbar {
                    a: IconButton(Plus, label = "Add"),
                    b: IconButton(Minus, label = "Remove"),
                    c: IconButton(Copy, label = "Copy"),
                    d: IconButton(Trash, label = "Delete"),
                },
            },
        }
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

fn strip_rects(width: f32) -> (Rect, Rect, Vec<Rect>) {
    let mut ui = Harness::build(Strip { width }, (720.0, 480.0), |_| {});
    ui.frame();
    let world = ui.app().world();
    let get = |path: &str| {
        let entity = rndr_kit::entity::<Strip>(world, path).unwrap();
        (entity, *world.get::<Rect>(entity).unwrap())
    };
    let (host, room) = get("side/bar");
    let bar = *world.get::<Rect>(children_of(world, host)[0]).unwrap();
    let buttons = ["a", "b", "c", "d"].map(|b| get(&format!("side/bar/{b}")).1);
    (room, bar, buttons.into())
}

#[test]
fn a_toolbar_takes_the_room_its_parent_gives_not_the_window() {
    let (room, bar, buttons) = strip_rects(400.0);
    assert_eq!(room.w, 400.0);
    assert_eq!(bar.w, 400.0, "{bar:?}");
    assert!(
        buttons.windows(2).all(|p| p[0].y == p[1].y),
        "a row: {buttons:?}"
    );
}

#[test]
fn a_toolbar_too_narrow_for_a_row_stacks_its_buttons_full_width() {
    let (room, bar, buttons) = strip_rects(100.0);
    assert_eq!((room.w, bar.w), (100.0, 100.0));
    for pair in buttons.windows(2) {
        assert_eq!(pair[0].x, pair[1].x, "a column: {buttons:?}");
        assert!(pair[0].y < pair[1].y, "in order: {buttons:?}");
    }
    assert!(
        buttons.iter().all(|b| b.w == 100.0),
        "full width: {buttons:?}"
    );
}
